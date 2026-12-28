<div align="center">

# GlyphForge

**Craft type. Shape identity.**

*A desktop font editor for people and AI agents. Version 0.1 alpha.*

![Rust](https://img.shields.io/badge/Rust-2021-orange?style=flat-square&logo=rust)
![OpenType](https://img.shields.io/badge/Export-TTF%20%7C%20OTF%20%7C%20WOFF2%20%7C%20VF-7c3aed?style=flat-square)
![Code Mode](https://img.shields.io/badge/AI%20Automation-Code%20Mode%20CLI-10b981?style=flat-square)

<br />

<a href="docs/media/glyphforge.mp4"><img src="docs/media/glyphforge.webp" alt="GlyphForge in 48 seconds" width="100%" /></a>

**[Watch the film with sound](docs/media/glyphforge.mp4)** (48 seconds)

</div>

---

## Overview

GlyphForge is a desktop font editor written in Rust on the [Min SDK](https://github.com/syndrixoff/Min). It draws glyphs, kerns, builds variable fonts, edits OpenType features and exports finished fonts. Everything it can do is also available to scripts and AI agents.

Its only direct dependencies are `min-engine` and `min-host`. Those bring in about 160 third-party crates for the desktop window and about a dozen without it. All font code is in this repository.

**Documentation:** start with [docs/](docs/README.md): [getting started](docs/getting-started.md), [tutorial](docs/tutorial.md), [AI guide](docs/ai-guide.md), [comparison with other editors](docs/comparison.md).

---

## Screenshots

All pictures show Inter Variable, rendered by `glyphforge-preview`.

<img src="docs/screenshots/01_font_map_dark.png" alt="Font Map" width="100%" />

| | |
|---|---|
| <img src="docs/screenshots/02_glyph_studio_dark.png" alt="Glyph Studio, dark" /><br />**Glyph Studio** | <img src="docs/screenshots/03_glyph_studio_light.png" alt="Glyph Studio, light" /><br />**Light theme** |
| <img src="docs/screenshots/04_variations_sigma.png" alt="Variations" /><br />**Variations:** axes, masters, instances | <img src="docs/screenshots/05_superkerning.png" alt="Kerning" /><br />**Kerning:** pairs and classes, per master |
| <img src="docs/screenshots/08_features.png" alt="Features" /><br />**Features:** every rule of the font | <img src="docs/screenshots/09_actions.png" alt="Actions" /><br />**Actions:** with a live preview |
| <img src="docs/screenshots/06_notepad_specimen.png" alt="Notepad" /><br />**Notepad:** shaped text at several sizes | <img src="docs/screenshots/07_codemode.png" alt="Code Mode" /><br />**Code Mode:** scripts with full undo |
| <img src="docs/screenshots/10_hints.png" alt="Hints" /><br />**Hints:** stems and alignment zones | <img src="docs/screenshots/11_colour.png" alt="Colour layers" /><br />**Colour:** layers, gradients and palettes |
| <img src="docs/screenshots/12_sketch.png" alt="Sketch" /><br />**Sketch:** pencil lines behind the glyph | <img src="docs/screenshots/13_instructions.png" alt="Instructions" /><br />**Instructions:** TrueType programs, line by line |

---

## What it does

| Area | In short |
|---|---|
| Drawing | 22 tools, cubic and quadratic curves, snapping, booleans, image tracing, a sketch layer |
| Guides | At any angle, for the whole font, one master or one glyph; kept in UFO, Designspace, Glyphs and Fontra files |
| Shapes | A list to name, order, lock and hide them, the same in every master; a right-click menu on the canvas |
| Live filters | Weight, slant, distortion, extrude, shadow, corner shapes, skins from another glyph, glue and a mesh dragged on the canvas |
| Anchors | Placed where they fit, lined up while dragged, exact values, copied between glyphs, all marks shown at once |
| Font info | Names, rights, sizes and export settings on one page |
| Actions | Transforms, contour repair, effects, metrics, accents, kerning, variation, font info |
| Variable fonts | Any number of axes, masters anywhere, named instances, glyph swaps, static export |
| OpenType | All substitution and positioning types, feature code, marks from anchors |
| Kerning | Pairs, classes and exceptions, per master, with suggested values |
| Opens and saves | GFORGE, TTF, OTF, WOFF, WOFF2, UFO, Designspace, Glyphs, Fontra, VFJ, Type 1 |
| Hinting | Automatic for TrueType and PostScript, or set by hand on the canvas: stems, edges, alignment zones; TrueType hint commands placed by clicking points (align, link, between, deltas); TrueType instructions written line by line with a pixel preview and run step by step |
| Colour | Colour layers, palettes and gradients on the canvas and blend modes, exported as COLR and CPAL; PNG, JPEG and TIFF pictures of glyphs as sbix |
| Automation | Code Mode in the app, in a shell and over MCP |
| Finding things | A command palette (`Ctrl+P`) and one-click buttons |
| Designing | Compare any number of fonts over yours; anatomy, review and all-weight sheets for agents |

Limits are listed openly in [Features](docs/features.md) and [File formats](docs/formats.md).

---

## Build and run

You need Rust 1.78 or newer and the Min SDK in `../Min`. Linux is the tested system; `zenity` or `kdialog` provides the file dialogs.

```bash
cargo build --offline --features desktop --bin glyphforge
```

```bash
./target/debug/glyphforge path/to/Font.ttf
```

Settings: `MIN_BACKEND=soft` draws without the graphics card, `GLYPHFORGE_EXPORT_DIR` sets the export folder.

### Scripts and AI agents

```bash
cargo build --offline --no-default-features --bin glyphforge-codemode
```

```bash
./target/debug/glyphforge-codemode -e 'open("Font.ttf"); action_all("bold", "6 4"); export_otf("*", "Bold.otf")'
```

`glyphforge-codemode --mcp` is an MCP server with one tool. Setup and recipes are in the [AI guide](docs/ai-guide.md).

### Tests

```bash
cargo test --offline --no-default-features
```

---

## Code

[AGENTS.md](AGENTS.md) has the module map and the rules for changing the code.

## Status against FontLab 9

See the [comparison](docs/comparison.md) for what each editor has and [Features](docs/features.md) for the limits.

## Licence

Copyright (c) 2026 Syndrix.tech. GlyphForge is free software under the [GNU General Public License, version 3](LICENSE): use it, read it, change it and share it. Changed versions that you share must come with their source under the same licence. The fonts you make with it are yours.

The [Min SDK](https://github.com/syndrixoff/Min), which is needed to build GlyphForge, is a separate project under the same licence.

The film was made with [nakkash](https://github.com/lefinehq/nakkash). Its app pictures are real frames of GlyphForge; its two voices are computer generated (Fish Audio S3 Pro) and its music was made for it by a script.

## Contributors

- [haripriyanr](https://github.com/haripriyanr): author
- [SYNDRIX (syndrixoff)](https://github.com/syndrixoff): publisher and co-author

## Help and contributing

- **In the app:** `F1` opens a short guide, `F2` or the **Docs** button the manual with its ten chapters and a search.
- **Questions and bugs:** [SUPPORT.md](SUPPORT.md) and the [issue forms](https://github.com/syndrixoff/GlyphForge/issues/new/choose).
- **Contributing:** [CONTRIBUTING.md](CONTRIBUTING.md) and the [code of conduct](CODE_OF_CONDUCT.md).
- **Security:** a font file that crashes or hangs the app is reported as [SECURITY.md](SECURITY.md) says.
