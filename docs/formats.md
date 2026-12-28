# File formats

| Format | Open | Save | Kept |
|---|---|---|---|
| `.gforge` | yes | yes | Everything. Use it as the working file |
| TTF | yes | yes | Outlines, components, all code points, metrics, names, substitutions, positioning, colour layers and gradients |
| Variable TTF | yes | yes | Axes and their mapping, all masters, named instances, positioning per master; hints are written |
| OTF (CFF) | yes | yes | Outlines, metrics, features; stem and zone hints are written |
| Variable OTF (CFF2) | yes | yes | Everything a variable TTF keeps, with cubic curves and varying hints |
| WOFF, WOFF2 | yes | yes | Same as the font inside. WOFF2 collections cannot be opened; `.ttc` and `.otc` can |
| Type 1 `.pfb` `.pfa` | yes | yes | Outlines, names, encoding. No kerning: the format keeps that in a separate `.afm` file, which is not read |
| UFO 3 | yes | yes | Outlines, components, anchors, guides, kerning groups, features, sketches |
| Designspace + UFO | yes | yes | Axes and maps, masters, instances, glyph swaps, kerning, anchors and sketches per master |
| Glyphs `.glyphs`, `.glyphspackage` | yes | yes | Masters, axis mapping, instances, glyph swaps, colours, components, anchors, kerning per master, features, sketches |
| FontLab `.vfj` | yes | yes | Outlines, components, strokes (expanded), masters, kerning |
| FEA | yes | yes | Substitutions, positioning, classes, lookups, scripts, languages |
| SVG | as artwork | one glyph | Shapes become outlines, see below |
| PDF, Illustrator `.ai`, EPS | as artwork | proof (PDF) | One page or drawing into one glyph, see below |
| PNG, JPEG, TIFF, PGM, PPM | trace | proof (PNG) | |
| BDF bitmap font | as background | yes | Bitmaps of the outlines at chosen pixel sizes, see below |

## What gets lost, format by format

- **Font information:** copyright, trademark, manufacturer, description, licence, the web addresses, sample text, vendor ID, embedding rights, version, underline and all line metrics are read and written in every format but Type 1, which holds the copyright, trademark, embedding rights and version only. Of texts in many languages the English or default one is kept. The version text is written as `Version` and the number; what stands after a semicolon is dropped.
- **Shapes:** names, order, locks, hidden shapes and filters of single shapes are kept in UFO, Designspace, Glyphs and Fontra files under a key of their own; other programs see one drawing without the hidden shapes. When another program has added or removed contours or components, the shapes become one again and the hidden ones come back.
- **FontLab `.vfj`** files hold no hidden or locked shapes, live filters, tags, label colours, proposals, links, TrueType or stem hints, metaballs, sketches, glyph swaps, colour layers, glyph axes, saved filters, export profiles or design grid. The export names those the font has. Keep a `.gforge` beside it.
- **WWS bit** of `OS/2` (the family differs only in weight, width and slope): kept everywhere but in `.vfj`.
- **UFO:** what GlyphForge does not edit (other `fontinfo.plist` and `lib.plist` entries, groups not used for kerning, extra layers, notes, images, guidelines and `lib` entries of glyphs, the `data` folder) is written back as it was to UFO, Designspace and `.gforge`. PostScript and style-map names go when the family or style is renamed, as they would be wrong. Code Mode and the status line say so when another format leaves such data out. Colours and identifiers of anchors and points are not kept.
- **Glyph swaps** (feature variations): single glyphs, and at most 8 different ranges on export. A swap may depend on several axes at once. Each condition set of a Designspace rule becomes a swap; a rule about an axis that is not there is left out, and opening the file says so.
- **Shapes of swaps:** Designspace and Fontra switch between glyphs, so a shape drawn only for a swap is saved as a new glyph such as `A.bracket1`.
- **Colour:** COLR and CPAL become layers and palettes. SVG, CBDT, sbix, and COLR tables with varying paints or with blending that a list of layers cannot say, are copied as they are, and only while the glyph order is unchanged. Adding or removing a glyph drops them. The light and dark marks of palettes are not kept.
- **Sketches** are the `public.background` layer in UFO and the background in Glyphs. Those of masters that hold only some glyphs are kept in `.gforge` and Glyphs files, not in Designspace.
- **Metaballs and proposals** are kept in the `lib` of a UFO glyph, in Designspace too. Balls whose outline another program changed become a plain outline, and opening the file says so. Glyphs and Fontra files keep only the outline of the balls and no proposals.
- **When a save leaves something out** (proposals, balls, label colours, the other masters of a UFO), `save_as` and the status line name it.
- **Metrics that vary** (`MVAR`): x-height, cap height, typographic and Windows heights and line gap are kept. Underline and strikeout stay the same in every master.
- **Style names** (`STAT`) of an opened font are kept in `.gforge`, Designspace (as axis labels) and font files. Other source formats do not hold them; exports from those make them from the named instances and masters.
- **Axes that move each other** (`avar` version 2) are kept from an opened font, used by the preview and static exports, and written back to variable fonts. They cannot be edited. Once an axis is changed they no longer fit and are left out, with a warning; source formats other than `.gforge` do not hold them.
- **Glyph export and names:** which glyphs are not exported and their names in fonts are read from and written to Glyphs files (`export`, `production`) and UFO and Designspace files (`public.skipExportGlyphs`, `public.postscriptNames`). Fontra and `.vfj` files do not hold them; `.gforge` does.
- **Links:** metrics formulas are read from and written to Glyphs, UFO and Designspace files under the names Glyphs and glyphsLib use, and Fontra files as custom data. Recipes go into the same files, where only GlyphForge follows them. FontLab `.vfj` and Type 1 files keep the numbers, not the links.
- **At most 128 masters** are read from a variable font, fewer from one with more than 15,600 glyphs. A warning counts the places left out.
- **Pictures that are shown:** PNG (not interlaced), JPEG (baseline and progressive; grey, colour, CMYK) and TIFF (plain, LZW, deflate, PackBits; grey, colour, CMYK, palette; 1 to 16 bits).
- **Snapshots of glyphs, and pictures added to them:** kept in `.gforge`, and under keys of their own in UFO, Designspace, Glyphs, Fontra and `.vfj` files. In a Designspace each UFO holds the snapshots of its own master. FontLab passes over these keys and may drop them when it saves a `.vfj` itself. Font files hold the pictures (`sbix`), and the snapshots only when **Font info › Snapshots in fonts** (`export_snapshots yes`) asks for it: they go into a table of their own, `GFsn`, which other programs pass over but which anyone can read.
- **Design grid:** kept in `.gforge`, in Glyphs files (`gridLength` and `gridSubDivision`), and under a key of its own in UFO, Designspace and Fontra files. `.vfj`, Type 1 and font files do not hold it.
- **Smart components:** Glyphs files keep glyph axes whose drawings lie at the two ends of each axis, with the values of the components. Where a drawing lies in between, the save message names it. UFO and Designspace files hold the outline instead.
- **Glyphs:** what a `.glyphs` file or package says and GlyphForge has no place for (backup layers, notes, categories, user data, custom parameters, kerning groups no pair uses, instances that are switched off) is written back to it, also from a `.gforge` project made from that file, which keeps the text of the file for this. It does not go into other formats. A file of format 2 is saved as format 3; its hints of glyphs and font-wide settings that have other names there may be lost, and axis places are written on the scale of the axis map. Rotated components become outlines. Glyph swaps are bracket layers, read from format 2 and 3, also where the master itself is the one with a limit. Instances that are switched off are not used, and opening the file says so. Saving over a `.glyphspackage` removes the files of glyphs that are gone.
- **Damaged fonts:** a TTF, OTF, WOFF or WOFF2 with wrong counts or offsets opens with what can be read, and a warning says that something is left out; one that cannot be read at all is refused with the reason
- **FEA:** `include(file)` is filled in when a `.fea` file or a source font is opened, so the code stands on its own afterwards. The path is looked up beside the font (for UFO and Fontra also inside it) and beside the file that includes it; files outside the font's folder, or for a Designspace outside the folder of the Designspace, are not read. Mistakes are reported with file and line. Tables other than `GDEF` and values that vary are skipped. For stylistic sets the English name is kept; other languages, tooltips and sample texts are not. Glyphs named like a keyword of the language are written without escaping.
- **Instructions** of an opened TrueType font are kept and written back. A glyph whose outline was changed needs new ones.
- **UFO 2, FontForge `.sfd`, BDF, VFC and FLA:** not supported.

## SVG artwork

`import_svg("a", "art.svg", 700)` adds the shapes of a file to a glyph. The height is that of the ink; `"frame=1000"` scales the drawing area instead, so the icons of a set keep their sizes, and `"own"` takes one SVG unit as one font unit. A fourth value sets the bottom, a fifth one master instead of all.

- Read: paths with all commands, rectangles, circles, ellipses, polygons, polylines, lines, `use` and symbols, nested groups and transforms, `viewBox`, simple style rules, both fill rules. Strokes become shapes with their caps and corners.
- Named in the message when a file has them: text, pictures, clipping, masks, filters, markers and hidden parts are left out or ignored; dashes become whole lines; all colours become ink.

## PDF, Illustrator and EPS artwork

The same command, `import_svg` (or `import_art`), the Import vector artwork action and Open read `.pdf`, `.ai` and `.eps`. `logo.pdf#2` is the second page. The crop, media or bounding box is the drawing area for `frame=`, a turned page comes in turned, and one point is one unit for `own`.

- Read in PDF and `.ai`: paths, fills with both rules, strokes, transforms, forms, packed streams (Flate, ASCII85, ASCIIHex) and packed objects.
- Read in EPS: the drawing operators of PostScript with the short names a file defines, as written by cairo, Ghostscript and Matplotlib-like programs; Illustrator files by their own short names, also the pre-PDF `.ai`. A file with a preview picture in front is read too.
- White shapes cut into what was painted below them; a drawing that is all white becomes ink. Other colours all become ink.
- Named in the message: text (turn it into outlines first), pictures in PDF, gradients, patterns, clipping other than the page, soft masks, layers that are switched off (their shapes come in too), dashes.
- Refused with a reason: encrypted PDF; LZW or predicted streams; EPS with pictures, gradients or operators that are not listed above; `.ai` saved without PDF compatibility.
- Limits: 32 MB a file, 64 MB unpacked, 20000 path segments (40000 with repeated painting), 4000 stroked ones, 5000 shapes, drawings whose lines cross too often to be merged (about 6000 crossings), and many white shapes cut one by one out of large ink.

## BDF bitmap fonts

`action("export_bdf", "12 16 24")` writes one `.bdf` file for each size from 4 to 200 pixels per em, from the master on the canvas or `in=Bold`; a folder may follow the sizes. A pixel is black when the outline covers at least half of it. There is no hinting, and BDF has no place for kerning, features or colours. A glyph with several code points stands once for each.

`action_all("background_bdf", "old.bdf")`, or Open in the app, puts the bitmaps behind the glyphs with the same code point, or else the same name, at the font's units per em, to draw over. A glyph that has a background keeps it unless `replace` follows the file name. Widths are not taken over.

## Fontra (`.fontra`)

Opens and saves: axes with their maps, masters, outlines, components (also placed on font axes), anchors, advance widths and heights, code points, kerning, feature code and glyph swaps. Colour layers, palettes and named instances are kept in `customData`, which other programs carry along but do not show. Rotated or skewed components are drawn as outlines. Axes that belong to one glyph are kept with their drawings, and so are sources that hold only some glyphs. Guides and images are not read. Saving over an existing folder keeps what other programs added: other keys, their `customData`, and layers that belong to no source. Folders written here have been read back by GlyphForge, not yet by Fontra itself.
