# Getting started

## Build

You need Rust 1.78 or newer and the Min SDK in a folder next to this one (`../Min`).

```bash
cargo build --offline --features desktop --bin glyphforge
```

```bash
./target/debug/glyphforge path/to/Font.ttf
```

Linux is the tested system. Windows and macOS builds have not been tried. The Open and Save dialogs use `zenity` or `kdialog`. If the graphics card is a problem, set `MIN_BACKEND=soft`.

## The window

- **Top bar:** pages (Font Map, Glyph Studio, Variations, Kerning, Features, Actions, Notepad, Code Mode), then Open, Save, Undo, Redo and the theme switch.
- **Left rail:** 19 drawing tools. Rest the pointer on one to see its name.
- **Right side:** masters, quick filters, the check of the current glyph, and export buttons.
- **Bottom line:** what just happened, or why something did not work.

## A first change

1. `Ctrl+O` and choose a font: TTF, OTF, WOFF, WOFF2, UFO, Glyphs, Designspace, VFJ, Type 1 or a `.gforge` project.
2. On the **Font Map**, type a name to search, then click a glyph. It opens in the Glyph Studio.
3. Drag a node. The change is in the project at once.
4. `Ctrl+Z` takes it back, `Ctrl+Y` brings it back.
5. Open **Notepad** and type a word to see it in text.
6. `Ctrl+S` saves the project as `.gforge`. This format keeps everything.
7. Press **TTF**, **OTF**, **WOFF2**, **Variable TTF** or **Variable OTF** on the right to export.

Exports go to the current folder, or to `GLYPHFORGE_EXPORT_DIR` if you set it.

Next: the [tutorial](tutorial.md).
