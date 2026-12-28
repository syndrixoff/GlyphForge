# Tutorial

Each part stands alone. Keys and tools are listed in [Shortcuts and tools](shortcuts.md).

## 1. Draw a glyph

1. Make a glyph: **Actions → Glyph → New glyph**, values `a.new 600`.
2. Choose the **Pen**. Click for a corner. Press and drag for a curve; the handle follows the pointer.
3. Click the first node to close the shape.
4. Choose **Contour** to edit. Drag nodes and handles. Drag over an empty area to select several. `Enter` switches a node between corner and smooth, `Ctrl+U` turns a straight segment into a curve.
5. Arrow keys nudge the selection. `Delete` removes it.

Curves can be quadratic (TrueType) or cubic (PostScript). They are kept as drawn and converted only when a format needs the other kind.

## 2. Guides and snapping

- Press on a ruler and drag into the canvas to place a guide.
- With the Contour tool, drag a guide to move it. Drop it on a ruler to remove it.
- The magnet button turns snapping on: guides, metric lines, sidebearings, other nodes and the design grid: 10 units until you set another with the Design grid action. While you drag a point it also offers edges, centres and stem widths, and the grid button beside it shows the grid.

## 3. Combine and clean shapes

- `Ctrl+M` merges overlapping contours.
- **Actions → Contour** has subtract, intersect, exclude, add extremes, simplify, balance, harmonize, round and direction repair. The preview shows the result before you run it.
- **Actions → Effect** has embolden, offset, outline, shadow, round corners and ink traps.

An action runs on the open glyph, or on every glyph if you switch the button under the preview. It changes all masters, so they stay compatible. One `Ctrl+Z` takes the whole run back.

## 4. Trace an image

Choose the **Autotrace** tool and pick a PNG, JPEG, TIFF, PGM or PPM. The dark area becomes outlines with curves and corners. Large, clean black-on-white images work best. Trace, then run **Simplify** if there are too many nodes.

To draw by hand over a picture instead, press the picture button at the lower right of the canvas and choose the image. It is fitted between baseline and cap height, press again to hide it, and it is never exported.

**Sketch first.** The **Sketch** tool draws loose pencil lines behind the glyph. Set the width and how much your hand is smoothed, then drag. A line that ends where it began is closed. Click a line to pick it: the slider changes its width, `Delete` removes it, and the eraser takes away every line it touches. **Copy the outline here** puts the present shape on the sketch layer, to draw over it. **Turn into outlines** adds the lines as shapes of their width. The sketch stays in the project and never reaches the font file.

## 5. Accents and components

1. Open a base letter and run **Glyph → Add top and bottom anchors**, or place them by hand with the **Attach** tool.
2. In the mark glyph, name the matching anchor `_top` or `_bottom`.
3. Run **Glyph → Build accented glyph** with a character such as `é`, or with `latin1`, `latin` or `all`.

Built glyphs use components, so they follow later changes to the base letter. **Decompose** turns them into outlines.

## 6. Spacing

- Drag with the **Metrics** tool to change the advance width.
- **Actions → Metrics** sets width and both side bearings by number, or centres the glyph.

## 7. Kerning

1. Open the **Kerning** page and click a pair. It is drawn between two H.
2. Left and right arrows change it by 5. `Delete` removes it.
3. Type `A V -60` and press `Enter` to set a pair. Class names work too: `@L_A @R_V -60`. Type a plain name to filter the list.
4. The wand suggests a value from the shapes.

**In a variable font** the page edits the master chosen on the right. A master keeps its own value only where it differs from the default one, and the exported font changes the kerning smoothly between them.

## 8. OpenType features

The **Features** page lists every feature of the font with its scripts and rules.

- Add a rule at the bottom: `f i -> f_i`, `a -> a.alt`, `a -> a.alt | a.ss01`, or `ss01: a -> a.alt` to start a new feature.
- Name a stylistic set as applications show it: `ss01: name "Open digits"`.
- Context works as in feature code: `sub a' b by a.alt`.
- The two buttons at the top open and save the whole set as a `.fea` file. A mistake in the file is reported with its line, and the font stays as it was.
- **Actions → Kerning → Build mark features** makes `mark` and `mkmk` from the anchors.

## 9. Variable fonts

1. **Actions → Variation → Set axis**: `wght 100 400 900 Weight`.
2. On **Variations**, move the sliders to where the new master should be and press **Add a master here**. It starts as the interpolated design.
3. Choose the master on the right, then edit its glyphs. Keep the same nodes in the same order. Where a master does not hold the glyph, a faint shape shows how it looks there; the button below it makes it a drawing of its own. The dot beside each master is green when the open glyph fits.
4. Move the sliders to see any place between the masters.
5. **Add a named instance here** stores a style such as SemiBold.
6. The export button on this page writes the design at the sliders as a static font. **Actions → Variation → Export static fonts** writes all named instances.
7. `Ctrl+E` exports the variable font as TTF. The Glyph Studio has buttons for **Variable TTF** and **Variable OTF**.

**Swap a glyph along an axis.** To give the heavy dollar sign a simpler shape, draw `dollar.alt` and run **Swap glyph along an axis** with `dollar wght 600 900 dollar.alt`.

## 10. Proof your text

**Notepad** shows text at several sizes through the font's real features, kerning and marks, including Tamil and Arabic. The second field turns features on and off and sets the language:

```
ss01 -liga cv01=2 lang=ta
```

## 11. Hinting

Hints tell the screen which stems and edges to keep crisp at small sizes. They are made for you; change them only where a glyph looks wrong.

1. Choose the **Hints** tool. Blue bands are horizontal stems, green ones vertical stems. Faint means automatic.
2. Drag across a stem to add a hint. Drag an edge to move it; it snaps to the outline. Click a band to pick it, then drag it, nudge it with the arrows or press `Delete`.
3. The stem button in the card turns the picked hint into a single top or bottom edge and back.
4. The strip at the left holds the alignment zones: heights such as the baseline and x-height, each with its overshoot. Drag their lines, or drag on an empty place for a new one.
5. The arrow buttons in the card go back to automatic. A red hint touches no edge and has no effect.

The first change copies the automatic hints into the glyph. Each master has its own.

## 12. Colour glyphs

1. Open a glyph with several shapes and choose the **Colour** tool.
2. Press the layers button. Every shape becomes a layer with its own glyph, such as `percent.color1`.
3. Click a layer on the canvas or in the card, then click a colour below. The first swatch is the text colour, the last one adds a colour. The sliders change the picked colour everywhere it is used.
4. The plus button adds the whole shape as another layer; the pen opens a layer to redraw it.
5. Add a second palette for dark backgrounds. It has the same colours in the same order; change those that need it.

6. For a gradient, pick a layer and press one of the gradient buttons under **Paint**. Drag the handles on the glyph to place it. Click the bar to add a colour, drag a dot to move it, and click a swatch to give the picked dot another colour. The zigzag button chooses what follows the last colour.

Programs without colour support show the plain glyph.

## 13. Export

| Button | Result |
|---|---|
| TTF | TrueType with hinting |
| OTF | PostScript curves with stem and zone hints |
| WOFF2 | Compressed for the web |
| Variable TTF | One file with all masters, with hinting |
| Variable OTF | The same with PostScript curves and hints (`CFF2`) |

Look at **Font info** in Actions first: family name, version, ascender, descender and line gap end up in the file. The **Issues** filter in the Font Map lists glyphs with wrong direction, open contours or empty segments.
