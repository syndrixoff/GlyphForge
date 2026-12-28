# AGENTS.md — GlyphForge Engineering Guide

This file defines the architecture, invariants, build/test commands, and conventions for AI coding agents working on **GlyphForge**.

## 1. Non-Negotiable Invariants

1. **Min SDK changes go in `../Min/`**: GlyphForge is built on the Min SDK (`min-engine`, `min-host`). When a feature or fix belongs in the SDK, change it in the Min repo itself and use it from there.

2. **Zero New External Crates**: Keep `Cargo.toml` strictly limited to `min-engine` and optional `min-host`. All parsers (`.vfj` JSON, `.ttf`, `.ufo` XML/plist, `.glyphspackage`), geometry engines, OpenType binary compilers, and auto-hinters must remain pure Rust.

3. **Zero Compiler Warnings**: Every `cargo test --offline --no-default-features` and `cargo build --offline --features desktop --bin glyphforge` must complete with `0` warnings.

4. **Disk & Build Discipline**: Keep `[profile.dev] debug = 0` in `Cargo.toml`. Avoid unnecessary `--release` builds of `wgpu`/`min-host` in constrained sandbox environments.

5. **Visual Verification**: Any UI change in `src/studio_ui.rs` or font compiler change in `src/ttf_compiler.rs` / `src/otf_cff.rs` must be visually verified by rendering and inspecting a screenshot or FreeType/HarfBuzz proof PNG before reporting completion.

## 2. Repository & Module Map (`~95,000` lines)

| File | Lines | Responsibility | 
| ----- | ----- | ----- | 
| `src/model.rs` | 867 | Core data model (`FontProject`, `Glyph`, `GlyphLayer`, `Element`, `Contour`, `Node`, `Master`, `DesignAxis`, `Sigma`, `UndoStack`). | 
| `src/geometry.rs` | 748 | Bézier curve evaluation, quadratic/cubic conversion, `slice_glyph_with_line` (Knife), Smart Corners (G2), Live Ink Traps, Power Brush, Stem, Optical Oblique, Contour Doctor audit. | 
| `src/variations.rs` | 132 | Master compatibility validation, Sigma non-linear intermediate delta regions, Bracket Layers. | 
| `src/kerning.rs` | 255 | Superkerning classes, `auto_space_font`, `auto_kern_corpus`, pair lookup & adjustment. | 
| `src/opentype.rs` | 742 | OpenType feature structures (`SingleSubst`, `LigatureSubst`, `PairPos`, `MarkBasePos`) and `.fea` export. | 
| `src/ot_layout.rs` | 1,060 | Pure-Rust binary `GDEF`, `GPOS`, and `GSUB` table compiler (`DFLT`, `latn`, `taml`, `tml2`). | 
| `src/ttf_compiler.rs` | 2,823 | Binary SFNT assembler; `compile_static_ttf`, `compile_static_ttf_hinted`, `try_compile_variable_ttf`, `try_compile_variable_otf` (`fvar`, `gvar`, `STAT`, `glyf`, `loca`, `cmap`, `OS/2`, `name`, `post`, `GDEF`/`GPOS`/`GSUB`). | 
| `src/ttf_compiler/cff2.rs` | 759 | `CFF2` for variable OTF: blended charstrings, varying hints, shared contours. |
| `src/tt_hinter.rs` | 1,187 | Pure-Rust TrueType auto-hinter generating `cvt `, `fpgm`, `prep`, `gasp`, and per-glyph hinting bytecode. | 
| `src/otf_cff.rs` | 986 | Pure-Rust `OTTO` OpenType compiler with native cubic CFF v1.0 (`CFF `) Type 2 CharStrings. | 
| `src/importers.rs` | 2,601 | FontLab `.vfj` importer (open-contour round-stroke expansion + component transforms) and binary `.ttf` importer. | 
| `src/gsub.rs` | 1,350 | Structured `GSUB`/`GDEF` model: binary import, compiler (lookup types 1-8, extension), text form for `.gforge`. |
| `src/gpos.rs` | 1,383 | Structured `GPOS` model: import, compiler (lookup types 1-9), text form. Kerning lookups follow the project's kerning once it is edited. |
| `src/gvar_import.rs` | 698 | Reads `fvar`, `avar` and `gvar` (packed points and deltas, untouched-point interpolation) for variable font import. |
| `src/features.rs` | 453 | Readable feature/lookup/rule lines, `add_rule`, `remove_feature`: used by the Features page and Code Mode. |
| `src/boolean.rs` | 775 | Overlap removal (union) that keeps line, quadratic and cubic segments. |
| `src/project_io.rs` | 1,217 | Native lossless `.gforge` project file (atomic save, load). |
| `src/formats_io.rs` | 916 | `.ufo` v3 import/export, `.glyphspackage` import/export, WOFF 1.0 (`wOFF`), and Brotli WOFF 2.0 (`wOF2`). | 
| `src/glyph_db.rs` | 215 | Built-in Adobe Glyph List (AGL) and full Tamil Unicode name/codepoint database (`unicode_for_name`). | 
| `src/font_map.rs` | 176 | Font Map Smart Filters (`All`, `Latin`, `Tamil`, `Marks`, `Ligatures`, `Issues`), search, and pagination. | 
| `src/keymap.rs` | 640 | Keyboard shortcuts: commands, usual keys, the user's `keys.txt`, conflicts. |
| `src/studio_ui/docs_view.rs` | 610 | The manual in the window (`F2`): chapters, search, and the keys while it or the guide is open. |
| `src/studio_ui/onboarding.rs` | 340 | The quick start guide (`F1`), shown at the first start. |
| `src/studio_ui/keys_ui.rs` | 350 | Runs the command of a key; gives a command a key from the palette. |
| `src/export.rs` | 720 | Export profiles, web page and style sheet, `Order` (one export), `write_file` and `Batch`: files that appear only when complete. Write every exported file through them. |
| `src/studio_ui/export_ui.rs` | 300 | Exports on a thread of their own, queue, profile buttons. |
| `src/effects.rs` | 1,800 | Live filters on glyph layers and elements (delta, weight, slant, roughen, warps, extrude, shadow, corner shapes, blur), their `live_…` actions and text form. Outlines that show come from `ttf_compiler::flatten_layer_components`. |
| `src/effects/shaping.rs` | 330 | The skin, glue, mesh and blur filters. |
| `src/shapes.rs` | 560 | The list of shapes of a glyph: order, names, hide, lock, split, join, the same in every master; what counts contours follows; the list in source files. |
| `src/studio_ui/shapes_view.rs` | 620 | The shapes card and the menu of a right click on the canvas. |
| `src/studio_ui/mesh_view.rs` | 145 | The points of a live mesh on the canvas. |
| `src/filters.rs` | 330 | Free tags on glyphs, search conditions, saved Font Map filters. |
| `src/studio_ui/filter_bar.rs` | 115 | Saved filters and tags in the Font Map. |
| `src/codemode.rs` | 995 | Transactional Code Mode scripting engine with automatic rollback on error. | 
| `src/theme.rs` | 147 | Dark OLED & Light Studio color palettes (`StudioTheme`). | 
| `src/studio_ui.rs` | 6,217 | Complete Min SDK retained-scene desktop UI (`GlyphForgeApp`), 21 tools, inspector dock, 1-click export buttons, and native Open/Save dialogs. | 
| `src/studio_ui/kern_groups_view.rs` | 190 | The groups of the Kerning page: make, fill, rename, delete. |
| `src/studio_ui/kern_view.rs` | 160 | Kerning on the canvas and in the proof strip: the value of the open master, right-to-left order. |
| `src/studio_ui/shell.rs` | 700 | Glyph sidebar and filters, tool bar, metrics card, proof strip, right panel, command palette, tool keys. |
| `src/studio_ui/glass.rs` | 115 | Frosted glass, shadows and the arrival of what opens over the window. Put every new card that covers the window over `build_veil`. |
| `src/studio_ui/compare_view.rs` | 250 | Compare mode: the list of other fonts over the canvas and beside Font Map cells. |
| `src/studio_ui/file_guard.rs` | 480 | New font, the question before unsaved work is dropped, recovery copies. |
| `src/path_edit.rs` | 500 | Hand editing of paths: smooth points that stay smooth, segments picked, dragged and split, the same change in every drawing that matches. |
| `src/path_commands.rs` | 180 | Code Mode commands for points, segments and paths by number. |
| `src/path_ops.rs` | 380 | Break, join, start point and extension of paths; lining up and transforming picked points. |
| `src/studio_ui/select_ui.rs` | 430 | Shift and double-click selection, the box that scales and turns it, pen on path ends, joining by dragging, path commands of the palette, start arrows. |
| `src/studio_ui/path_ui.rs` | 320 | Dragging points, handles and segments on the canvas, adding points. |
| `src/studio_ui/edit_tools.rs` | 220 | Rectangle and ellipse tools, X/Y/W/H of the selection, nudging with handles. |
| `src/compare.rs` | 130 | A second font: matching glyphs and masters, differences. |
| `src/study.rs` | 700 | Skeletons, structure review, copied share, strokes to outlines, all-weight sheets (Code Mode `skeleton`, `draw`, `review`, `sheet`). |
| `src/tt_commands.rs` | 1,240 | TrueType hint commands (align, link, double, between, delta): text form, following the outline, compiling, from automatic hints, the `tt_…hint…` actions. |
| `src/tt_code.rs`, `src/tt_interp.rs` | | TrueType instructions: kept, written as text, run for previews. |
| `src/source_colors.rs` | | Colours, hints and sketches in UFO, Designspace and Glyphs files. |
| `src/guides.rs` | 390 | Guides of the font, a master or a glyph: angle, how UFO, Glyphs and Fontra write them, their actions. |
| `src/studio_ui/guide_view.rs` | 511 | Guides on the canvas: made on rulers, picked, dragged, turned, and their card. |
| `src/studio_ui/info_form.rs` | 406 | The font info form: the "Font info" actions on one page, per master where they differ. |
| `src/studio_ui/curve_aids.rs` | 480 | Tunni lines, audit marks on the canvas, the SVG button. |
| `src/studio_ui/instruct_tool.rs` | 370 | Instructions tool: TrueType programs line by line, hinted pixels and points. |
| `src/studio_ui/tt_hint_tool.rs` | 530 | Hint commands on the canvas: arrows, placing by clicks, the Hints tab of the Instructions card. |
| `src/studio_ui/hint_tool.rs` | 543 | Hints tool: canvas, alignment zone strip, inspector card. |
| `src/studio_ui/color_tool.rs` | 753 | Colour tool: layers on the canvas, layer and palette card. |
| `src/studio_ui/sketch_tool.rs` | 334 | Sketch tool: pencil, eraser, picking, card. |
| `src/sketch.rs` | 346 | Sketch layer: freehand smoothing, strokes to outlines, actions. |
| `src/color_paint.rs` | 788 | Paints of a colour layer: gradients, placement, `COLR` version 1, shading of a point. |
| `src/hints.rs` | 539 | Stem hints, alignment zones, automatic hints, hinting actions. |
| `src/desktop.rs` | 138 | `min-host` `Demo` adapter (`GlyphForgeDesktop`) and `run_desktop_with_path`. |
| `src/postscript.rs` | 3,910 | CFF and Type 1: reading, Type 1 export, stem and zone hints, glyph name tables. |
| `src/color_fonts.rs` | 1,332 | Colour layers and palettes, `COLR` version 0 and `CPAL`, actions; other colour tables kept verbatim while the glyph order is unchanged; pictures of glyphs, added or read from `sbix` and `CBDT` (`strikes`). |
| `src/font_snapshots.rs` | 142 | Snapshots in compiled fonts, table `GFsn`, only when `export_snapshots` is on. |
| `src/jpeg.rs`, `src/tiff.rs` | 417, 263 | JPEG and TIFF reading. Ask through `trace::rgba` and `trace::size`, which know every kind. |
| `src/glyphs_io.rs` | 950 | `.glyphs` and `.glyphspackage` import and export. |
| `src/glyphs_keep.rs` | 500 | Keeps what a read Glyphs file says beside the project and merges it into the saved file. |
| `src/glyph_meta.rs` | | What a glyph is in source files and at export (`Glyph::meta`). |
| `src/designspace_io.rs` | 487 | `.designspace` with UFO sources: axes, maps, rules, masters, instances. |
| `src/contour_ops.rs` | 467 | Simplify, extremes, balance, harmonize, offset and similar contour work. |
| `src/actions.rs` | 1,363 | The `ACTIONS` table and its code. It drives the Actions page, Code Mode, MCP and `docs/actions.md`. |
| `src/font_info.rs` | 530 | Font info of every format: names, vendor, embedding, versions; what only a UFO knows. |
| `src/joining.rs` | 500 | Joining features for Arabic and other scripts (`joining_features`). |
| `src/fea.rs` | 1,731 | Feature code reader and writer. |
| `src/fontra_io.rs` | 420 | Fontra `.fontra` folders, read and written. |
| `src/metaball.rs` | 330 | Metaballs: the field, its tracing into cubic outlines, ball edits. |
| `src/varc.rs` | 250 | `VARC`: components placed elsewhere on the axes, with their transform variations. |
| `src/audit.rs` | 660 | Outline audit: what is untidy in a drawing and where, and the safe repairs (`audit_fix`). |
| `src/carets.rs` | 210 | Ligature carets of `GDEF` as `caret_1` anchors: reading, writing (variable too), the action. |
| `src/masters.rs` | 280 | Renaming and removing masters, removing an axis, the map of an axis. |
| `src/more_glyphs.rs` | 290 | Adding lists of glyphs, and copying glyphs from another font file. |
| `src/master_match.rs` | 950 | `match_masters`: repairs masters that do not interpolate without changing their look. |
| `src/stat.rs` | 420 | `STAT`: reading, writing, names made from instances and masters. |
| `src/smart.rs` | 540 | Axes that belong to one glyph (smart components): places, shapes between them, their actions and text form. A drawing on them is a layer named `Regular @ width=100`; `smart::home` gives its master. |
| `src/studio_ui/live_card.rs` | 230 | The card of the live filters in the right panel and the outline of their result. |
| `src/studio_ui/smart_card.rs` | 260 | The card with sliders for glyph axes and smart components. |
| `src/suggest.rs` | 400 | What a dragged point could line up with: edges, centres, stem widths, tangents (Code Mode `suggest`). |
| `src/studio_ui/suggest_view.rs` | 120 | Snapping to those and their guides on the canvas. |
| `src/reinterpolate.rs` | 310 | `reinterpolate`: a glyph drawn again in one master from the others, between or past them. |
| `src/grid.rs` | 95 | The design grid of a font and its place in source files. |
| `src/studio_ui/grid_view.rs` | 125 | The grid on the canvas, and the keys for the next and previous master. |
| `src/links.rs` | 1,130 | Metrics formulas and recipes: parsing, order, `Watch` (updates followers after an edit), link actions. |
| `src/align.rs` | 250 | Components that sit on anchors follow them (`component_align`); run by `links::Watch`. |
| `src/parts.rs` | 310 | One anchor or component at a time (rename, delete, add, move, remove) and which marks hang where. |
| `src/line.rs` | 250 | A shaped line of text that follows width changes, and `line_info`. |
| `src/studio_ui/line_view.rs` | 260 | The edited glyph in that line: neighbours, clicks, kerning on both sides. |
| `src/studio_ui/parts_view.rs` | 640 | Anchors and components on the canvas: pick, drag, mark preview, and their card. |
| `src/lig_anchors.rs` | 260 | `ligature_anchors`: `top_1`, `top_2` from the letters of a ligature. |
| `src/damaged_files.rs` | 290 | Tests that open damaged copies of small fonts under a memory limit. Readers check counts with `fit`, `count_at` and `spend` in `src/gsub.rs`. |
| `src/checks.rs` | 210 | Release checks of a whole font (Code Mode `check`). |
| `src/svg_import.rs` | 1,280 | SVG artwork to outlines: XML, styles, path data, transforms, fill rules, strokes. |
| `src/vector_import.rs`, `src/vector_import/` | 1,900 | PDF, AI and EPS artwork: `pdf_read.rs` (objects, streams, pages, operators), `eps.rs` (a bounded PostScript machine); shapes go through `svg_import::assemble`. |
| `src/bdf.rs` | 330 | BDF bitmap fonts written from outlines, and read as glyph backgrounds. |
| `src/outputs.rs` | 280 | Install for testing and printing a proof; the actions that write outside the project. Tests never touch the real font folder or printer. |
| `src/trace.rs` | 528 | Image reading (PNG, PGM, PPM; `rgba` for all kinds) and tracing; `inflate`. |
| `src/proof.rs` | 444 | Shaped text pictures for the Notepad and `proof`. |
| `src/pdf.rs` | 420 | Proofs as PDF pages with vector outlines (`proof_pdf`). |
| `src/shape_steps.rs` | 840 | Feature debugger: applies the rules of the compiled font one lookup at a time (`shape_steps/plan.rs` order of features, `indic.rs` syllables, `report.rs` steps as text). |
| `src/studio_ui/steps_view.rs` | 330 | Feature steps on the Features page. |
| `src/history.rs` | 380 | Earlier drawings of one glyph from git: list, read, restore; git run safely. |
| `src/studio_ui/history_view.rs` | 170 | The history panel of the open glyph. |
| `src/encodings.rs` | 250 | Encodings of the Font Map: built-in ones, files, filled and missing slots. |
| `src/studio_ui/encoding_view.rs` | 160 | The Font Map ordered by an encoding, and the choice of one. |
| `src/studio_ui/checks_view.rs` | 220 | Joining and colliding-mark findings in the window; the panel other lists use. |
| `src/shape_steps/syllabic.rs` | 500 | Syllables and reordering of Khmer, Myanmar and Universal Shaping Engine scripts; `table.rs` holds the character classes and is made by `scripts/gen_shaper_table.py`. Compare with real fonts: the ignored test `fuzz_steps`. |
| `src/collisions.rs` | 500 | Marks and dots that run into other ink in shaped text (Code Mode `collisions`, `check`). |
| `src/connected.rs` | 190 | Which sides of a glyph join the next letter (forms, headline scripts); spacing and kerning leave them alone. |
| `src/autofit.rs` | 500 | Automatic spacing (composed glyphs follow their base) and automatic kerning by groups for every script of the font. |
| `src/kern_groups.rs` | 300 | Kerning groups (make, edit, rename, remove, list), the kerning two glyphs really get (`kern_shown`), and which way a pair runs (`Directions`: right-to-left pairs also move the glyph). |
| `src/joins.rs` | 340 | Joining letters whose strokes do not meet (Code Mode `joins`, `check`). |
| `src/samples.rs` | 180 | Sample texts by script and language for proofs. |
| `src/instances.rs` | 548 | Designs at any axis location, static instances, new masters. |
| `src/woff.rs` | 681 | WOFF and WOFF2 packing and unpacking. |
| `src/icons.rs` | 457 | Vector icons of the interface. |
| `src/brotli/` | 1,011 | Brotli coder and decoder, deflate coder. The dictionary is from RFC 7932 (see `NOTICE.md`). |

### Binaries (`src/bin/`)

* `glyphforge` (`--features desktop`): Native desktop window application.

* `glyphforge-codemode`: Scripts for AI agents (`--script`, `-e`, `--json`, `--sdk`, `--actions`, `--mcp`).

* `glyphforge-preview`: Headless PNG renderer for studio UI snapshots.

* `glyphforge-e2e`: Multi-pass GUI state & rendering regression auditor.

* `glyphforge-bench`: 1,000-glyph variable font compile/export benchmark.

## 3. Build, Test & Verification Commands

```
# Unit and integration tests (514 tests, about two seconds)
cargo test --offline --no-default-features

# Build native desktop binary
cargo build --offline --features desktop --bin glyphforge

# Build standalone Code Mode CLI
cargo build --offline --no-default-features --bin glyphforge-codemode

```

### Live X11 Desktop Smoke Test

When verifying interactive GUI clicks or shortcuts on headless X11 (`DISPLAY=:1`):

* Set `MIN_BACKEND=soft` if GPU acceleration is unavailable in the container.

* Use `GLYPHFORGE_OPEN_PATH`, `GLYPHFORGE_SAVE_PATH`, `GLYPHFORGE_NO_DIALOG=1`, and `GLYPHFORGE_EXPORT_DIR` for deterministic automation without blocking on `zenity`.

* Remember to set X11 input focus (`XSetInputFocus`) before sending `xdotool key` shortcuts in WM-less Xvfb sessions.

## 4. UI Widget Tag Ranges (`src/studio_ui.rs`)

Preserve existing `WidgetTag` ranges when adding new controls:

* `100..=109`: Window chrome (`100` drag, `101..103` min/max/close, `104` theme toggle, `105` Open, `106` Save, `107` Undo, `108` Redo, `109` Run Code Mode)

* `500..=508`: the box round selected points (`500..=507` scale squares, `508` turn knob)

* `1001..=1008`: Workspace tabs (`GlyphStudio`, `VariationsSigma`, `Superkerning`, `NotepadSpecimen`, `CodeMode`, `FontMap`, `Features`, `Actions`)

* `1101..=1110`: Canvas feature pills (`Quick Preview`, `Snap`, `Rainbow`, `Elem Color`; `1105` fit, `1106` background image)

* `200..=249`: live filter card (`200` open and close, `201..=214` add chips, `215..=218` rows, `219` next rows, `220..=223` smaller and larger, `225..=227` remove, move up, expand)

* `550..=599`: anchors on the canvas (`550..=569`) and the anchors and parts card (`570` open and close, `571..=580` buttons, `581..=587` rows), edit in line (`588`, kerning `589..=592`)

* `600..=647`: shapes card (`600` open and close, `601..=609` buttons, `611` next rows, `612..=623` rows, `624..=635` eyes, `636..=647` locks); `650..=679`: right-click menu; `700..=735`: points of a live mesh

* `1200..=1299`: Master selector rows (`1280` / `1281` draw or remove a glyph in a master, `1184` redraw it from the others)

* `1300..=1399`: Glyph selector (`1300` previous glyph, `1301` next glyph, `1302` open Font Map)

* `1400..=1409`: Live actions & filters (`Stem`, `Smart Corners`, `Ink Traps`, `Oblique`, `Paste Special`)

* `1410..=1419`: Binary export buttons (`1410` TTF, `1411` OTF, `1412` WOFF2, `1413` variable TTF, `1414` variable OTF)

* `1500..=1599`: Superkerning controls

* `1600..=1609`: Canvas surface & inline kerning controls

* `1700..=1729`: Font Map filters, pagination, and search clear

* `1740` / `1741..=1759`: save the Font Map search / saved filters; `1760`: set the key of a palette line; `1761` / `1762..=1764`: new export profile / run one

* `1800..=1899`: Features page (`1800..1859` feature rows, `1860`/`1861` list pages, `1863` remove feature, `1864`/`1865` rule pages, `1866` add rule)

* `1730` / `1731`: Notepad text and feature fields

* `1867` / `1868`: open and save feature code

* `1870..=1899`: feature steps (`1870` open or close, `1871`/`1872` previous and next, `1873`/`1874` text and options, `1875..=1899` rows)

* `341..=399`: font info form (`341`/`342` master, `350..` choices; its fields are `1900..`)

* `400..=419`: guide card (`400..=402` X, Y, angle, `403..=405` level, upright, italic, `406..=408` where it shows, `409` lock, `410` delete, `411` close)

* `1900..=1969`: Actions page; `2400..=2419` its group chips

* `2070..=2073`: metrics card fields: left side, width, right side, recipe

* `1980..=1985`: axis sliders; `1990..=1992`: Variations buttons; `2100..=2199`: master and instance rows

* `1160..=1183`: smart card (`1160` sliders, `1168` rows, buttons from `1176`); `1185` design grid

* `2000..=2021`: 22-tool bar over the canvas; `2030..=2037` recent glyph tabs; `2040`/`2041` accept/discard a proposal; `2050` all masters behind the glyph; `2051..=2055` new font and the question about unsaved changes

* `450..=499`: kerning groups on the Kerning page (`450` groups or pairs, `451` delete, `452` more members, `453..=469` group rows, `470..=499` members)

* `300..=319`: check lists and their panel (`300..=302` checks, `303` close, `304..=306` pages and show again, `307` panel, `308..=319` rows); `320..=327` Font Map encoding; `328` more export profiles; `329..=340` glyph history

* `2460..=2505`: compare card; `2500..=2999` go to `shell_click`: palette, sidebar (`2520` cells, `2930` filters), one-click buttons (`2600`), palette rows (`2700`), metric nudges (`2900`), coordinate fields (`2910`), proof strip (`2920`)

* `1120..=1159`: hint commands in the Instructions card (`1120` tab, `1121..1125` kinds, `1126` direction, `1127` choice, `1128` from automatic, `1129..1131` delete and move, `1132` field, `1134`/`1135` pages, `1136`/`1137` delta step, `1140..1155` rows)

* `2200..=2219`: Hints tool card; `2220..=2273`: Colour tool card (buttons, `2240` layer rows, `2250` swatches, `2270` sliders, `2274..2280` paint kind and gradient bar, `2290..2293` gradient handles, `2300..2331` gradient colours)

* `2340..=2351`: Sketch tool card

* `2360..=2399`: curve aids (`2360` SVG, `2361` tunni lines, `2362` audit marks, `2363` fix safe, `2370` tunni dots, `2378` audit flags)

* `2960..=2969`: quick start guide; `2970..=2989`: manual (`2976` the card of both, `2980..` chapters)

* `2420..=2459`: Instructions tool card (`2435..=2437` previous, step, reset, `2440` program lines); `3200..=3999`: hinted points on the canvas

* `3000..=3099`: Font Map grid cells; `3100..=3199`: metaball handles

* `4000+`: contour nodes and handles (`NODE_TAG_CONTOUR = 4000`, `NODE_TAG_ELEM = 4_000_000`, see `encode_node_tag`)

## 5. Known Gotchas

* **`space` Glyph Unicode Fallback**: Some `.vfj` files omit `"unicode"` on `"space"`. Always resolve missing codepoints via `glyph_db::unicode_for_name(name)` in both TTF and CFF OTF `cmap` encoders so `U+0020` never renders as `.notdef`.

* **VFJ Open Contours & Components**: FontLab `.vfj` files store both open brush strokes and nested `elementData.component` transforms. Keep component resolution in `importers.rs` intact when modifying the importer.

* **No Unwired Dead Code**: Keep all helper functions wired or behind unit tests so `-D warnings` / default `cargo check` remains at `0` warnings.

* **Docs that a test checks**: after changing `ACTIONS`, run `glyphforge-codemode --actions > docs/actions.md`. After changing commands, refresh `docs/codemode.md` from `--sdk`.

* **Code Mode error paths**: a failing line restores the project, but files already written stay.

* **Comparing exports**: `head.modified` is the current time. Set `SOURCE_DATE_EPOCH` before comparing two files byte by byte.

* **Commit credits**: every commit credits `haripriyanr <79777421+haripriyanr@users.noreply.github.com>` and `SYNDRIX <290440650+syndrixoff@users.noreply.github.com>`, one as author and the other in a `Co-authored-by` line. No AI authors or trailers.
