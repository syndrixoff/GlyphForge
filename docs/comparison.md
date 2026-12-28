# Comparison

Updated 27 December 2026.

**How to read this.** GlyphForge entries were tested. FontForge was used in the benchmarks. FontLab 9 was run for opening and exporting fonts; the rest of its column comes from its published feature list. Glyphr Studio 2 (`v2.10.9`), Shift (`v0.2.0`), Runebender (`0.1.0-alpha.2`), and Fontations (`fontc 2.0.1` / `write-fonts 0.56.0`) were judged from their releases, notes and source code in December 2026, not by using them, so their columns may miss something. The same goes for Fontra and BirdFont. "Partly" is explained below the table.

| | GlyphForge | FontLab 9 | FontForge | Fontra | BirdFont | Glyphr Studio 2 |
|---|---|---|---|---|---|---|
| Runs on | Linux tested | Windows, macOS | Linux, Windows, macOS | Browser with a local server, or Fontra Pak | Linux, Windows, macOS | Browser / installable PWA |
| Price and source | Free, open (GPL-3.0) | Commercial | Free, open | Free, open | Free, open | Free, open (GPL-3.0) |
| Cubic and quadratic curves | yes | yes | yes | yes | yes | cubic |
| Boolean operations | yes | yes | yes | yes | partly | yes (`bezier-boolean`) |
| Image tracing | yes | yes | with an extra program | no | yes | no |
| Variable fonts | yes | yes | partly | yes | no | no |
| Kerning per master | yes | yes | no | yes | no | no (single-master kern classes) |
| Every GSUB/GPOS type | yes | yes | yes | through feature code | partly | partly |
| Feature code files | yes | yes | yes | yes | no | no |
| Colour fonts | yes | yes | no | partly | no | no |
| Automatic hinting | yes | yes | yes | no | no | no |
| Hint editor | stems, zones, TrueType commands | yes | yes | no | no | no |
| Opens `.glyphs` | yes | yes | no | yes | no | no |
| Opens `.designspace` | yes | not confirmed, exports it | no | yes | no | no |
| Writes WOFF2 | yes | yes | yes | yes | no | yes |
| Python scripting | no | yes | yes | no | no | no |
| MCP server | yes | yes, with its own program | no | no | no | no |

- *GlyphForge, colour fonts:* layers, gradients, palettes, all 28 COLRv1 blend modes (`color_blend`), can be edited, and PNG, JPEG or TIFF pictures added (`color_bitmap`, exported as `sbix`). Pictures of an opened font are shown and kept as they are, and so are blended layers that the layer list cannot hold.
- *GlyphForge, hint editor:* stems and zones, TrueType hint commands placed on the canvas (align, link, double, between, delta), plus a TrueType instruction editor with a pixel preview and step-by-step debugger (Prev/Step/Reset, live stack, RP0–2, freedom vector, storage, and IP/step count).
- *Glyphr Studio 2 (`v2.10.9`, Nov 2026):* Vanilla JS + Vite + HTML5 Canvas PWA with IndexedDB undo. Replaced OpenType.js with **Font Flux JS** in `v2.10.0` and added live OTF/TTF binary preview in `v2.10.2`; exports OTF, TTF, WOFF, WOFF2, and SVG, and supports kerning classes and composite glyphs, but has no variable fonts, no UFO/Designspace/Glyphs support, no `.fea` code, no hinting, and no CLI/MCP.
- *FontForge, variable fonts:* reads and writes them through its older multiple master tools.
- *BirdFont:* spacing and kerning classes, ligatures; no general lookups.
- **TruFont** is no longer developed.
- **Runebender** has its own section below.
- **Fontations (`write-fonts 0.56.0`, `read-fonts 0.47.0`, `skrifa 0.50.0`, `fontc 2.0.1`, `fea-rs 2.0.0`), fontmake, fontTools, AFDKO** are build tools and libraries without a drawing window. `fontc 2.0.1` is TrueType-only (no CFF/OTF, no CFF2, no PostScript hinting, and no static instance interpolation). GlyphForge used their test files to check its own reading of UFO, Designspace, Glyphs and FEA.

## Against Runebender

[Runebender](https://runebender.org/) (`0.1.0-alpha.2`, December 2026) was rewritten in 2026 under FontGarden from the Google Fonts ecosystem, licensed under Apache 2.0 or MIT. Read from its source and release documents in December 2026; it was not run.

| | GlyphForge | Runebender `0.1.0-alpha.2` |
|---|---|---|
| Size & stack | ~97,700 lines of Rust; `min-engine` and `min-host` (minimal deps) | ~310,000 lines of Rust (`runebender_core` + `runebender_editor`, Xilem/Masonry, WebGPU + CPU fallback, ~880 packages) |
| Packaging | Build from source (Linux tested) | Notarized macOS Apple Silicon DMG, Linux, and browser Wasm/WebGPU PWA |
| Sources | GFORGE, UFO, Designspace, Glyphs, Fontra, VFJ; opens TTF, OTF, collections, WOFF, WOFF2, Type 1 | UFO, Designspace, Glyphs, Fontra (written back in place); opens NUFO, Babelfont, Hyperbezier, TTF and OTF (as editable UFOs) |
| Export | TTF, OTF, variable TTF and OTF, WOFF, WOFF2, Type 1 | TTF and WOFF2 (static or variable) + `gftools` STAT |
| Hinting | Automatic TrueType hinter, hint editor, TrueType instructions kept and run | External `ttfautohint` only |
| Colour fonts | Layers and gradients and blend modes (`COLR`/`CPAL`), pictures (`sbix`) | Not wired in |
| Several fonts over the glyph | Any number | Not on the canvas; as cards in the proof view |
| Review for agents | Skeletons, structure review, sheets | Labelled proofs, thickness, collisions, grades, HOI playback; no skeletons found |
| Vertical metrics (`vhea`, `vmtx`) | Yes, variable too; no `VORG` | Yes, variable too |
| Google Fonts checks | Common checks (`check`) | Embedded Fontspector in browser QA worker; separate program on desktop |
| `VARC`, Fontra files | Yes, with axes of a single glyph | Yes, with axes of a single glyph |
| Joining features for Arabic and others | Made from glyph names | Made from glyph names |
| Metaballs, agent proposals & AI | Metaballs, atomic Code Mode + MCP (`--mcp`) with proposals | Metaballs (`img2bez`), full read/propose/apply MCP (Antigravity sidecar, Codex, Claude, Gemini CLI, Pi) + local neural/voice AI tools |
| Public project with contributors and releases | Public, early alpha, no outside contributors yet | Active public releases and contributors |

Runebender is further along as a drawing program, packaging story (notarized macOS DMG + browser Wasm/WebGPU PWA), and AI/QA workflow. GlyphForge is ahead on compiled fonts (CFF/OTF, CFF2 variable OTF, Type 1, TTC), FontLab VFJ, built-in hinting, colour font editing, and dependency footprint. Both write their edits into an existing Glyphs or Fontra file and keep what they do not know. For Fontra, GlyphForge keeps other keys, `customData` of other programs and layers without a source; guides and background images inside a layer are not kept.

## Against other Rust projects

Taken from each project's website, README, release notes or source in December 2026. None of them was run.

| | GlyphForge | Shift `v0.2.0` (alpha, Nov 2026) | OFFED `0.2` |
|---|---|---|---|
| What it is | Font editor (pure Rust) | Font editor (Rust core: `shift-engine`, `shift-font`, `shift-slug` GPU, `fontsrc`, `feanor`, forked `harfrust` + Electron/React UI) | Feature code editor for UFO fonts |
| Installers | Build from source | Linux, Windows, macOS installers | Linux, Windows, macOS |
| Variable fonts | Yes (TTF & OTF/CFF2) | Yes (TTF via `fontc 2.0.1`) | Planned |
| Kerning & proofing | Per master + live Notepad shaping | Per master, Spacing, Kerning, proof Pages, Hyperglot language QA | Through feature code |
| Feature code | Yes | Yes (with companion `feanor` `.fea` linter) | Yes |
| Opens | GFORGE, TTF, OTF, TTC, WOFF, WOFF2, UFO, Designspace, Glyphs, VFJ, Type 1 | `.shift` native; imports UFO, Designspace, Glyphs (read-only until Save as Shift); TTF and OTF view-only | UFO |
| Exports fonts as | TTF, variable TTF and OTF, OTF, WOFF, WOFF2, Type 1 | TTF, variable TTF (`fontc 2.0.1`) | TTF |
| Automatic hinting | Yes | None found | Not listed |
| Image tracing | Yes | None found | Not listed |
| AI agents over MCP | Full atomic font read/write over `--mcp` | Read/view/proof-only MCP (no font mutation; edits via `shift-cli`) | Not listed |

**Shift is the closest desktop peer.** It is ahead on cross-platform installers, GPU outline rendering (`shift-slug`), Hyperglot language QA, and a public user community. GlyphForge is ahead on formats (CFF/OTF, CFF2, WOFF2, VFJ, Type 1), built-in hinting, colour fonts, and full mutating MCP workflows.

`fontc`, `write-fonts`, `read-fonts`, `skrifa`, `ufo2fontir`, `babelfont`, `opentype`, `ab_glyph`, `fontdue`, `rusttype` and `rustybuzz` are libraries or command-line tools, not editors.

## Against commercial editors

From the makers' websites, December 2026. None of these was run.

- **Glyphs 4** (macOS): variable stroke pens, COLRv1 colour editing, visual kerning groups, Python plug-ins and a debugger. GlyphForge has the colour editing and kerning groups on its Kerning page, but no such pens and no Python; it runs on Linux and opens and saves Glyphs files.
- **RoboFont 4** (macOS): built around Python and UFO, with a large set of extensions. GlyphForge has no Python and no extensions.
- **FontCreator 16** (Windows, macOS): colour fonts, a visual OpenType designer with proofing, live validation and non-destructive masks. GlyphForge has colour layers and gradients, but no masks.

## Against FontLab 9

There is no measured percentage. The list below comes from FontLab's own help and its list of actions, read on 26 December 2026.

**Where GlyphForge is ahead**

- It runs directly on Linux.
- One script does a whole job, and a mistake undoes all of it. An agent sees one tool rather than many.
- Exports are fast and small: see [Benchmarks](benchmarks.md).
- The project file is plain text and holds everything.

**What both have**

Matching masters, linked metrics, accented letters that rebuild themselves, an outline audit with fixes, tunni lines, import of SVG, PDF, Illustrator and EPS artwork, bitmap font (BDF) export, installing fonts for a test, printing a proof, recovery copies, PDF proofs, TrueType hints placed on the glyph, stepping through the lookups of a text, glyph tags, export profiles with a web page, own keyboard shortcuts, custom encodings, the git history of a single glyph, live filters (moved points, weight, slant, roughen, envelope, wave, perspective, extrude, shadow, corner components, skin, glue, mesh, blur), named earlier drawings kept inside the font, a list of the shapes of a glyph to lock, hide and reorder them, a menu on the right mouse button, suggestions of edges, stems and tangents while a point is dragged, anchors and components dragged on the canvas, a preview of the marks on an anchor, and spacing and kerning in a shaped line of text. FontLab's versions have more options and years of use.

**What FontLab has and GlyphForge does not**

- Python scripts
- Older FontLab files (`.vfb`) and bitmap formats other than BDF
- Years of use by professionals. GlyphForge has been tested by programs, on Linux, for a few days.
