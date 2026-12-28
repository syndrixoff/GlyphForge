# Features

What works today, by area. The limits are listed at the end of each part. For steps, see the [tutorial](tutorial.md).

## Finding your way

- A glyph sidebar with search and filters by kind and script, a tool bar over the canvas, and a card with width, side bearings and zoom
- A strip under the canvas that shows your own proof text
- **Edit in line** on that strip puts the glyph between its neighbours on the canvas, shaped by the exported font (joining forms, ligatures, marks, kerning). Click a neighbour to edit it where it stands, set its bearings and width in the card under the canvas, and nudge the kerning on either side by 10 units (1 with Shift). The text is the one typed in the strip, else one made for the glyph. In Code Mode, `action("line_info", "text")` lists each glyph with its place, width, side bearings and kerning pair; `lsb`, `rsb`, `width` and `kern` change them. *Limits:* one line of 80 characters in the master on screen (`line_info`: the default master); a glyph no text leads to stands beside its neighbours unshaped; pairs are glyph pairs, so changing a class pair makes an exception; the line shows what the exported font does, so kerning that has no effect there (across a mark or an Arabic dot, or right to left) shows none
- A command palette (`Ctrl+P` or `/`) for every action, glyph, tool and page, and one-click buttons for the common ones
- Every command, tool and action can have its own [keyboard shortcut](shortcuts.md#your-own-keys): set in the palette, kept in a readable file, with import, export and reset; a key in use is named
- **New font** (`Ctrl+N`, or the plus at the top): one master, 1000 units, and empty glyphs for the letters, digits, punctuation and accents of Latin. Once they are drawn, the action Build accented glyph makes é, ü and the rest
- New, Open and Close ask first when the open font has unsaved changes
- A changed font is copied every 30 seconds to the user data folder (`~/.local/share/glyphforge/recovery` on Linux, `Application Support/glyphforge` on a Mac, `%APPDATA%\glyphforge` on Windows, or `GLYPHFORGE_DATA_DIR`). If GlyphForge ends early, the next start offers the copy. Your own file is never written by this, and the copy goes when you save or give up the changes

## Drawing and editing

- Rectangle and ellipse tools; typed X, Y, width and height of the selection; a curvature comb; the other masters faint behind the glyph
- Pen with corners and drag-out curves, Rapid for smooth curves through points, Power Brush, Knife, Cleaner, Trowel, Stem, Smart Corner, Ink Trap, Measure
- Quadratic and cubic curves side by side, without conversion
- Select, group move, nudge, copy, cut, paste, duplicate, unlimited shapes per glyph
- Smooth points stay smooth: dragging or nudging a handle turns the one on the other side, and a handle beside a straight line slides along it. Alt while dragging breaks the pair and makes the point a corner. Enter switches a point between smooth and corner in every master that matches
- Segments: drag one to reshape it (a curve bends by its handles, a straight line moves with its ends), Alt+drag a straight line to bend it, Ctrl+click or a click with the pen adds a point without changing the shape. New points and new handles go into every master that matches; the status line names those that did not. Code Mode: `drag_segment`, `curve_segment`, `insert_point`
- Open and closed paths: the pen goes on from either end of an open path, joins it to the end of another or closes it; an end dragged onto another end joins them. From the palette, or a key you give them: break the path at the selected point, join the two selected ends, start the contour at the selected point. An arrow beside the first point shows where a path starts and which way it runs. These go into every master that matches; points added with the pen go into the open master only, and the status line names the masters that then no longer interpolate. Open paths are not filled and are left out of exported fonts, and a path that is open in one master and closed in another does not interpolate. Code Mode: `break_path`, `join_ends`, `set_start_point`, `extend_path`
- Selection: Shift adds or takes away points and adds with a marquee, a double click takes a whole contour. Two or more points get a box that scales them (Shift keeps the shape, Alt works from the middle) and a knob that turns them (Shift: steps of 15 degrees). The palette lines points up left, centre, right, top, middle or bottom, and spaces them evenly. These change the open master only. Code Mode: `align_points`, `transform_points`
- **Shapes:** the list of the shapes of a glyph, opened with the button in the coordinates card. Rename, order (drag a row, or Up and Down), hide, lock, duplicate and delete them, split one into its outlines with their counters, join two, or make one of the contours you picked. This works in every master with the same shapes. A locked shape shows and is exported, but its points cannot be picked; a hidden one is left out of the canvas and of fonts. Moved points, corner shapes, curved paths and colour layers follow their shape. Code Mode: `list_shapes`, `move_shape`, `show_shape`, `lock_shape`, `split_shape`, `join_shapes`, `make_shape` and more
- **Right click** on the canvas: a menu for the point, contour, component or shape under the pointer
- Rulers, guides for the whole font, one master or one glyph, at any angle, snapping to guides, metric lines, sidebearings, nodes and grid
- A design grid for each font: `action("grid", "100 10")` gives lines every 100 units in 10 parts. Points snap to the parts, and a button under the canvas shows them. Kept in `.gforge`, Glyphs, UFO, Designspace and Fontra files
- Filled glyphs, component display, dark and light theme
- Undo and redo for everything, including whole-font actions
- Image tracing from PNG, JPEG, TIFF, PGM and PPM, and a background image per glyph to draw over
- SVG, PDF, Illustrator and EPS artwork as editable outlines: `import_svg` in Code Mode, the Import vector artwork action, or Open in the app; see [File formats](formats.md#svg-artwork)
- BDF bitmap fonts at chosen pixel sizes (`export_bdf`), and a BDF font as background to draw over
- **Tunni lines** (button under the canvas): point at a cubic curve or select its points. Dragging the line between the handles changes both by the same share; a click on its dot balances them
- **Sketch** tool: pencil lines behind the glyph, smoothed as you draw, with an eraser. They are saved with the project, never exported, and can be turned into outlines
- Guides: drag one from a ruler. With the Contour tool, click a guide to pick it, drag it, or turn it at its knob (Shift: steps of 15°). Its card has exact values, Level, Upright and Italic, where it shows (whole font, this master, this glyph), lock and delete. UFO, Designspace, Glyphs and Fontra files keep them. In Code Mode: `add_guide`, `remove_guide`, `list_guides`
- Suggestions while a point or handle is dragged, with Snap on: edges and centres of other contours, the stem widths the glyph already has, halfway between two neighbours, the middle of the width, and the direction in which the neighbouring curve or line arrives. Each is a thin guide with its value. In Code Mode `suggest("n", 0, 3)` lists them for a point, and `move_point` puts it there
- Glyph history from git: the commits that changed the open glyph of a UFO, designspace, `.glyphspackage`, `.glyphs` or `.gforge` source, the older drawing over the present one, and a button that restores it ("Glyph history (git)" in the palette; `history`, `history_show`, `history_restore` in Code Mode). It reads the history only and runs nothing that the repository sets up. The newest 200 commits of the glyph's present file are looked at
- Snapshots: `snapshot_save v1` keeps the drawing of a glyph under a name, in all masters or in one (`v1 in=Bold`); `snapshot_restore`, `snapshot_list`, `snapshot_delete`. Kept in `.gforge`, UFO, Designspace, Glyphs, Fontra and `.vfj` files. A compiled font holds them only after `export_snapshots yes` (**Font info › Snapshots in fonts**), because anyone who has the font could read those older drawings

*Limits:* the Sigma tool only shows curved paths between masters.

## Actions

All of them are in [Actions](actions.md): transform, booleans, extremes, simplify, balance, harmonize, embolden, offset, shadow, round corners, metrics, anchors, accents, kerning, hinting, colour, variation, font info. Each runs on one glyph or the whole font, on all masters, with a live preview.

*Limits:* no action chains saved as presets (use a Code Mode script), and no user plug-ins.

## Glyph set

- Font Map with search and filters for Latin, Tamil, marks, ligatures and issues
- Accented letters built as components from anchors
- `action("add_glyphs", "ก U+0E02-U+0E3A latin1")` adds every glyph of a list of characters, ranges, names or encodings that the font lacks. Accented letters are built from their parts where it has them
- `action("copy_glyphs", "Other.ttf | A B adieresis")` copies glyphs from any font file that can be opened, scaled to this em, with anchors, hints and the glyphs their components need. `*` takes all that this font lacks, `replace` at the end draws over glyphs. Each master takes the drawing of the other font at its place. A part that looks different here is drawn out. Kerning and features are not copied
- Colour labels and free text tags, found again with `colour:red` and `tag:draft`
- Searches by name, script, tag, colour, width and issue, combined with `not` and `or`: `script:arabic width:>600 not tag:done`
- Any search can be saved as a filter of the Font Map. Tags and filters are kept in the project, UFO, Designspace, Glyphs and Fontra files
- Unicode values from glyph names, several code points per glyph
- Check for wrong direction, open contours, zero-length parts
- Encodings in the Font Map: Latin-1, Windows 1252, Mac Roman, Adobe Standard or one from a text file (FontLab `.enc`, a Unicode mapping, a PostScript vector, a name per line). The slots come first in the order of their codes, empty ones included; a click on an empty slot adds its glyph, and one button adds all (`encoding`, `add_encoding` in Code Mode). The choice is of the window, not saved with the font

*Limits:* the encoding of the Font Map orders and fills it only; exported fonts keep their Unicode `cmap`.

## Kerning and spacing

- Glyph pairs, class pairs and exceptions, written as compact class tables
- Kerning groups made, filled, renamed and deleted on the Kerning page, in the actions (`kern_group`, `kern_group_remove`, `kern_group_rename`, `kern_group_delete`) and listed with `kerning()` in Code Mode
- Kerning per master, varying smoothly in the exported font. The canvas, the proof strip and the Kerning page show the value of the open master, group kerning included, and change only that master
- Right-to-left pairs move the glyph and its advance, and are drawn in reading order
- Suggested values from the shapes; automatic spacing and kerning for a whole font. Marks stay, and so do the sides on which Arabic, Syriac, Devanagari and other joined letters meet; those are kerned only where they do not join

## Live filters

A filter changes how a glyph shows and exports while the drawn points stay as they are. Filters stand in a list on the glyph, or on one of its elements (`element=N`), and run in order, elements first.

- `live_delta` moves chosen points by a stored offset. Points are named `contour.node`, taken from a box, or from the selection.
- `live_weight` and `live_slant` change weight and slant. The advance width is kept.
- `live_roughen`, `live_envelope` (arc and bend), `live_wave` and `live_perspective` distort.
- `live_extrude` and `live_shadow` use the boolean operations.
- `live_corners` and `live_ink_traps` round corners and cut traps.
- `live_corner_part` puts the open path of another glyph on corners between straight lines.
- `live_skin` repeats another glyph over the shape and cuts it out, or keeps what lies in both: `action("live_skin", "period 8 8 10 cut")`.
- `live_glue` joins parts that overlap or lie close together, and fills the inner corners where they meet with curves.
- `live_mesh` bends the shape by a grid of up to 5 by 5 cells. Drag its points on the canvas, one master at a time, or use `live_mesh_move`.
- `live_list`, `live_set`, `live_move`, `live_remove` and `live_expand` manage the list. `live_set` with `in=` gives one master its own numbers.

A new filter goes into every master. When the drawings of the masters interpolate and the filtered results would not, the filter is refused and the message says which master differs. This happens mostly with skin, glue, extrude, shadow and ink traps; a skin repeated once each way (`1 1`) fits more often than many small copies. A later edit of the drawing can bring the same about; `compat` and the variable export then name the glyph.

What a filter may make is limited, so that stacked filters or a hostile file cannot take all memory: 32 filters in a list, 20000 points, 32000 units from the origin, and 300 segments going into extrude, shadow and glue, and 900 at the edge of a skin. A blur is drawn on at most about 480 by 480 cells. An action past these is refused; a filter from a file past them is left out of what shows, and `live_expand` refuses.

`live_blur(radius threshold)` blurs the shape and traces it again: corners get round and narrow notches fill up. A threshold under 0.5 makes it bolder. Its points are new, so with several masters it is refused where the results would not match.

Renaming the glyph of a corner shape or a skin keeps the filters working, and such a glyph cannot be deleted. A new em size scales the filters. `match_masters` leaves alone a glyph that does not match and has moved points or corner shapes. Adding or removing points by hand renumbers them, so check `live_delta` and `live_corner_part` afterwards. Anchors, sidebearings and metric links still follow the drawing.

In the app, **Live filters** above the reshape buttons opens a card that adds filters, changes their two main numbers, reorders, removes and expands them. The canvas keeps the drawn points and shows the result behind them.

Filters are saved in `.gforge`. They are also saved in UFO, Designspace, Glyphs and Fontra files, those of single shapes with the list of shapes. `.vfj` files leave them out and the save message says so. Those files keep the drawing. Binary fonts get the filtered outlines.

## Live links

- **Metrics formulas** keep the left side, the right side or the width of a glyph at an expression: `=n`, `=n+10`, `=|n` (the opposite side of n), `=o*0.9`, `=(n+o)/2`, `=n@200` (measured at that height). Click a value under the glyph and type one, or use `action("link", "left =n")`. Each master works it out for itself; add `in=Bold` for one master only
- In a master with an italic angle, side bearings are measured along the slant, at half the x-height: in the metrics card, formulas, `lsb`, `rsb`, `center`, `line_info` and automatic spacing. The side lines on the canvas lean with it.
- **Recipes** such as `A+acutecomb` rebuild an accented glyph by anchors whenever its parts change. Accented glyphs built with `compose` have one. Click the code point under the glyph, or use `action("recipe", "A+acutecomb")`
- Linked glyphs follow in the same undo step as the edit. A linked side goes back to its formula when it is moved by hand; drawing in a glyph with a recipe ends the recipe. Both are said in the status line
- Components that sit on anchors follow them: moving `top` on a letter, or `_top` on a mark, takes the accents along, also in fonts that have no recipes. A component moved by hand stays put. `action("component_align", "list")` says which follow; `off acute` or `on acute` sets one component (saved in `.gforge`, Glyphs and UFO files)
- One anchor or component at a time, in every master: `rename_anchor`, `remove_anchor`, `add_component` (on the anchor it fits, or at a point), `move_component`, `remove_component`; `attached_marks` lists the marks that hang from each anchor and where, or the letters a mark hangs on
- A new anchor goes where it fits: over or under the middle of the drawing, along the slant of an italic, as high as other glyphs of that height have it (`action("set_anchor", "top")`). `action("copy_anchors", "a")` takes the anchors of another glyph
- While an anchor is dragged, with Snap on, it lines up with edges and centres of the outline, other anchors, and the heights the anchor has in other glyphs. X and Y in its card take exact values; Show all draws every mark that hangs from it
- On the canvas, anchors show as diamonds with their names. Drag one, or pick it and press the arrows or Delete. A picked anchor shows a mark hanging from it (or, on a mark, the letter under it); Previous and Next go through the others
- With the Contour tool, click a component to pick it, drag or nudge it, or delete it; it snaps to the anchors it can hang from. **Anchors** above the reshape buttons opens a card that adds and renames anchors, adds components, sets a component free or back on its anchor and opens its glyph. Dragging changes the master on screen only; adding, renaming and deleting change all masters
- Links in a circle are refused. Links that are out of date in an opened file stay as they are, shown in the warning colour and by `check()`, until their source changes or `update_links` is run

*Limits:* no conditions or functions in formulas, no kerning groups as a source, and offsets to an automatic place (`=+25` in Glyphs) are kept but not worked out.

## OpenType

- Every `GSUB` and `GPOS` lookup type is read and written, with scripts, languages, flags and mark sets
- Feature code (FEA) opened, saved and edited, `include` files filled in, with errors reported by file and line
- Feature steps: a text followed through the features, lookup by lookup, with the rules that matched, the glyphs looked past, and the glyphs with their positions before and after. The play button of the Features page, or `shape_steps("text", "ss01 lang=ta")` in Code Mode. Syllables are found and reordered for the Indic scripts, Khmer, Myanmar and the scripts of the Universal Shaping Engine (Sinhala, Tibetan, Javanese and others), following HarfBuzz. The result is checked against the shaper of the app, which is behind HarfBuzz for some of these (signs after punctuation above all); the run says when they differ. Not followed: Egyptian hieroglyph clusters, Hangul jamo features and stretching marks
- Collisions: marks and dots that run into their letter, another mark or a neighbour in shaped text, with the pair, the size of the overlap and the place (`collisions` in Code Mode; the release checks look at the sample texts). Composed glyphs are looked at inside, too: an accent or a pulli that touches the letter it is composed with. `every` tries each letter with each mark it has an anchor for, and all composed glyphs. Marks that are meant to touch, such as a cedilla, and other parts of one letter are left out
- Joining check: Arabic, Syriac, N'Ko and other right-to-left joining letters whose strokes meet with a step, a gap or a notch, measured in every pair of shaped letters, also through cursive anchors (`joins` in Code Mode, and in the release checks)
- Both checks in the window: the Checks button of the Font Map, or "Check joining strokes" and "Check colliding marks and dots" in the palette. They list the findings, and a click on a line opens its glyph
- `mark` and `mkmk` generated from anchors
- `curs` generated from `entry` and `exit` anchors by the same action, for scripts of both directions
- Ligature anchors: `top_1`, `top_2` and so on made from the anchors of the letters of a ligature, its components or the letters its name lists, adding only missing ones, replacing all, or only listing them (`action("ligature_anchors", "list")`)
- Ligature carets: where the text cursor stands inside a ligature, as anchors `caret_1`, `caret_2`. `action("ligature_carets")` places them halfway between the letters; opened fonts keep theirs. Carets given as the number of a point are not read

*Limits:* see FEA in [File formats](formats.md).

## Font collections

`.ttc` and `.otc` files open: the first font by default, or `fonts.ttc#2` for the third. Only TrueType and OpenType fonts are read from a collection, not Type 1.

## Vertical text

`vertical` (Actions page or `action("vertical", "1000 880")`) sets a glyph's advance height and the point vertical text hangs it from. TTF and OTF exports then carry `vhea` and `vmtx`, and they are read back from fonts and UFO (`height`, `public.verticalOrigin`). They can differ between weights (see below); there is no `VORG` table. `vertical_line` sets the ascender, descender and line gap of vertical lines (`vhea`) for the whole font; opened fonts and sources keep theirs, and `auto` is half the em to each side. A variable font keeps the values of its default master.

## Outline audit

The Contour check card, the magnifier button under the canvas and `audit(glyph)` in Code Mode find missing extremes, handles and lines that are almost level or upright, tiny segments, points inside straight lines or on top of each other, overlaps, doubled contours and kinks at smooth points. Each finding is marked on the canvas; its flag tells what it is and selects the point.

**Fix safe** (`action("audit_fix")`) repairs those marked `+`, which hardly change the shape (at most 2 units), in every master alike so that they still interpolate. Those marked `!` are left to you: lines off level, tiny segments, strong kinks and overlaps. Locked elements are never changed.

## Release checks

`check()` in Code Mode or MCP lists what would hold a release back: names and version, the spaces, basic Latin, digit widths, blank or open glyphs, code points that several glyphs share, widths, points and kerning too large for a font file, masters that do not interpolate, and line metrics. It covers common points of the Google Fonts checks and is not a replacement for Fontbakery or Fontspector.

## Font information

**Actions, Font info** is a form with all settings on one page. A value counts on Enter, Tab or when you click elsewhere; Escape puts the old one back. Heights and the italic angle can be set for all masters or for one. The same settings are actions for Code Mode. They set the copyright, trademark, manufacturer, licence, description, sample text, web addresses, vendor ID and embedding rights, and the line metrics for macOS (`hhea`) and Windows (`win`). They go into every font and source file. A new font starts with lines 1.2 em apart and with no designer or vendor.

## Vertical metrics per weight

`action("vertical", "height origin")` sets a glyph in every master; add a master's name for that master alone. Variable exports carry the change in `VVAR` and, for TrueType, in `gvar`; a variable OTF varies the height but not the top origin. Importing a variable font does not read the change back.

## Metaballs

`action("metaball", "x y radius")` adds a ball; balls that come near run into each other and are traced to one outline of cubic curves with points at the extremes. A strength below 0 (`"x y radius -1"`) carves a hole. With the contour tool, drag a ball's middle to move it and the dot on its rim to size it. `metaball_change` and `metaball_remove` work by number, in every master; `metaball_freeze` keeps the outline and forgets the balls. Balls are saved in `.gforge` only; other formats carry the outline. Once the points are edited by hand, the balls no longer redraw over them. Masters whose balls sit differently may trace to outlines that do not interpolate.

## Arabic and other joining scripts

`action("joining_features")` makes `isol`, `fina`, `medi` and `init` (and Syriac `fin2`, `fin3`, `med2`), and `rlig` for lam-alef, from the glyphs of the font: `beh-ar.init`, `uni0628.init`, `lam_alef-ar.fina`, `uni06440627.fina`, or the code points of Arabic presentation forms. It covers every script with joining letters in Unicode, such as Arabic, Syriac, N'Ko, Mandaic and Adlam. Letters that already have a rule in a feature keep it. The message lists forms that have no glyph. Other ligatures and `ccmp` are not made.

## Proposals

A script or an agent can offer a change instead of making it: the edits between `start_proposal()` and `propose("why")` wait beside the glyph, are saved in `.gforge`, and show over the canvas with Accept and Discard. **Next waiting proposal** and **Previous waiting proposal** (Ctrl+P, the Actions page, or `next_proposal()` in Code Mode) go through the glyphs that have one, and the card shows which of how many it is. A proposal for a glyph edited since is refused. Only glyph layers are held back, and other formats do not carry proposals.

## Variable components

A component can be drawn from another place on the axes than the glyph holding it, such as a heavy dot in a light letter: `action("component_location", "stem wght=700")`. Variable exports store it in `VARC`; renderers without `VARC` draw the same outlines from `glyf` or `CFF2`. Only glyphs made of components alone go into `VARC`, only with places on the axes of the font. UFO and Glyphs exports write such a component as its outline.

**Axes that belong to one glyph** (smart components in Glyphs, glyph axes in Fontra): a stem or shoulder glyph gets an axis such as `width`, and every glyph that uses it as a component gives its own value.

- `action("glyph_axis", "width 0 0 100")` adds the axis, `action("glyph_place", "width=100")` a drawing at its end. That drawing is a layer such as `Regular @ width=100`: choose it on the card over the canvas, or with `select("stem", "Regular @ width=100")`, and edit it with any tool
- The card shows a slider for each axis: of the glyph itself, to see the shape in between, or of the component picked in the list, in this master or in all of them. In Code Mode: `action("component_location", "stem width=40 in=Black")` (`stem#2` for the second one of the same glyph)
- Any number of axes and drawings, also between the ends and in some masters only; parts of parts; values past the end of an axis go on in a straight line
- Exports, static and variable, hold the outline that the component has in each master. `.gforge` and Fontra files keep everything; Glyphs files keep axes with drawings at their two ends. Saving says what a format leaves out

## Variable fonts

- Any number of axes, axis mapping, masters anywhere, named instances, static export of any location
- `rename_master` takes everything of the master along; `remove_axis` leaves the font at the default of the axis and says which masters and instances went; `axis_map` sets or clears the map of an axis in its own values (`wght 500=460`). `ascender`, `x_height`, `italic_angle` and the like take a master's name at the end to change it alone
- Reads and writes `fvar`, `avar` (version 2 kept as opened), `gvar`, `MVAR` and varying `GPOS`; writes `HVAR` and `STAT`
- Exports variable TTF and variable OTF (`CFF2`, with stem and zone hints that vary)
- Variable TTF files carry hints that follow the axes
- Style names (`STAT`) come from the named instances and masters, for each axis on its own, with the regular ones marked to be left out and Regular linked to Bold. A font that was opened with style names keeps them; `stat_auto` makes new ones
- A master may hold only some glyphs; the others are interpolated across it, with their kerning and metrics. A button draws a missing glyph there
- Glyph swaps along one or several axes, read from opened fonts and Designspace rules too
- Live preview with sliders and a compatibility check per glyph
- `reinterpolate` (or the button beside a master in Glyph Studio) draws a glyph in one master again from the others, at its place on the axes. It works for the default master too, and for the last one of an axis, where the change goes on in a straight line: look at those, since what the others do not show is a guess. It says how much of each master went in, and refuses when the others do not match or say nothing about that direction
- `match_masters` repairs masters that do not interpolate, against the default master or a named one: order, direction and start of contours, order of components, missing points, and lines where another master has a curve. Points are only added where they leave the shape as it is, glyphs that already interpolate are not touched, and what it could not repair is listed with the reason
- A named instance past the end of an axis, as some sources keep to extrapolate, is left out of fonts and sheets and named. A glyph that a rule swaps is drawn between the masters like any other, also in static instances and sheets

*Limits:* at most 8 ranges for glyph swaps. In an opened font, a change that starts partway along an axis where there is no master is approximated. 

## Hinting and export

- Automatic hinting for TrueType, OTF and Type 1
- **Hints** tool: horizontal and vertical stems, single edges, and alignment zones with overshoot, drawn and dragged on the canvas
- Standard stem widths, and hints per master
- Hints and zones in OTF and Type 1 files are read when you open them; overlapping stems of different contours are written with hint masks in OTF
- TTF, variable TTF and OTF, OTF, WOFF, WOFF2, Type 1, and all source formats in [File formats](formats.md)
- Compression for WOFF and WOFF2 is built in
- **Glyphs that are not exported:** `action("export_glyph", "off")` leaves a glyph, such as a part that others are made of, out of compiled fonts and BDF files; the glyphs made of it get its outlines
- **Production names:** a glyph whose name a font cannot hold, such as `beh-ar.init`, is called `uni0628.init` in compiled fonts; `production_name` sets another one for a glyph and `action("production_names", "no")` keeps all names. Arabic, Hebrew and basic Cyrillic names as Glyphs writes them (`beh-ar`, `alef-hb`, `Be-cy`) have code points
- **Export profiles**: a named set of formats (static and variable), instances or masters, a folder and options, all written with one click in the Export card or `export_profile("Web")`. When one file fails, none is written. A profile can add an HTML page with sliders and a style sheet with the `@font-face` rules. Profiles are kept in the project, UFO, Designspace, Glyphs and Fontra files. The card shows three profiles at a time and "More" steps through the rest
- In the window an export runs beside the editor on a copy of the font: later edits do not reach it, and the status line tells when it is done. An exported file appears only when it is complete

- **Instructions** tool: the TrueType instructions of a glyph, `fpgm`, `prep` and control values, read from opened fonts, edited line by line, with a pixel preview and numbered points. **Step** and **Prev** run the program line by line and show the stack, reference points, freedom vector and storage
- **Hint commands** for TrueType, without writing instructions: align a point to a zone or the grid, link points across a stem (single or double, with the standard stem), keep a point between two others, and move a point at chosen pixel sizes, before or after the rest follows (middle and final deltas). In the **Hints** tab of the Instructions tool a kind is chosen and its points are clicked on the canvas; the commands show as arrows over the hinted pixels and are listed, changed, reordered and removed in the card. `tt_hints_auto` (From automatic) starts from the automatic hints. They stay with their points when the outline is edited, reversed or merged, count in every master of a variable font, and replace the instructions of the glyph at export. In Code Mode: `get_tt_hints("E")`, `action("tt_hint", "link y 0.3 0.5 auto")`, then `hinted("E", 12)` for the points in pixels

*Limits:* hint commands along x show only where a rasterizer moves points sideways, as old Windows text does; today's screens skip them. A delta counts at its size in every design of a variable font. TrueType hints of Glyphs files are not turned into commands. The preview follows FreeType 2.15; older versions may differ in fonts whose instructions ask about smoothing. In Full mode the preview differs from FreeType on a few slanted strokes (about 1 glyph in 100 in DejaVu Sans Bold at 13 px). Where two stems of the same contour overlap, or any two in Type 1, the first one counts.

## Colour glyphs

- **Colour** tool: split a glyph into coloured layers, add, reorder and remove layers, pick them on the canvas
- Several palettes, for example for light and dark backgrounds; colours with opacity; layers in the text colour
- Shown in colour in the Font Map, the Notepad and proof pictures (`palette=1` picks a palette)
- Linear, radial and sweep gradients with any number of colours, set by handles on the canvas; they can go on, repeat or run back and forth
- Layers that are moved, turned or scaled, and groups of layers with one opacity, through actions
- Blend modes (`color_blend 1 multiply`): a layer or group mixes with all layers below it. All 28 modes are exported and shown in proofs; PDF proofs show the 15 that PDF has
- A picture on a glyph for a size in pixels (`color_bitmap add 128 star.png`): PNG, JPEG or TIFF, exported as `sbix`, shown on the canvas, in the Font Map, the Notepad and proofs. Pictures already inside an opened font (`sbix`, or `CBDT` as in Noto Color Emoji) are shown the same way. Colour layers go before pictures
- Written as `COLR` and `CPAL`, and read back: version 0 for flat colours, version 1 with gradients, opacity groups and blending

*Limits:* gradients are the same in every master of a variable font. `SVG`, `sbix` and `CBDT` glyphs, and `COLR` tables with varying paints or with blending that a list of layers cannot say, are kept as they are, not edited.

## Designing against other fonts

- **Compare** mode: any number of fonts in a list, laid over your glyph, each in its own colour; switch with `2` to `9`, also shown beside the Font Map cells
- For agents: `anatomy` (how a font looks, with no lines to trace), `skeleton`, `draw`, `review`, `sheet` and `compare` in Code Mode; see the [AI guide](ai-guide.md)

*Limits:* `review` checks how a letter is built, not its style.

## Proofing

- Notepad with several sizes, real shaping (Tamil, Arabic, Latin and others), features on or off, language choice
- Proof pictures from Code Mode, as a waterfall of sizes with `waterfall` or `waterfall=12,24,48`
- Sample texts for 29 scripts and 51 languages: leave the text empty and give `lang=ur` or `script=arabic`, in the Notepad too. Words the font cannot write are left out and reported
- Proofs as PDF with vector outlines, from the Actions page (**Proof as PDF**) or `proof_pdf` in Code Mode: page sizes, landscape, several pages, colour glyphs

*Limits:* in a PDF the edge of a gradient is an outline but its colours are a picture. The text in it cannot be searched or copied.
- **Printing:** the action Print a proof (`action("print_proof", "24 | Hamburg")`) makes the PDF proof and hands it to `lp`, or to `GLYPHFORGE_PRINT_COMMAND` (the program and its arguments, split at spaces; the file is added). Nothing is printed unless this action is run
- **Install for testing:** `install_test` builds the master on the canvas, `all` instances or the `variable` font as TrueType and copies them to `glyphforge-test` inside your font folder (`~/.local/share/fonts` on Linux, `~/Library/Fonts` on a Mac, or `GLYPHFORGE_FONT_DIR`); `uninstall_test` removes them. Files there that GlyphForge did not put there are never replaced or removed. On Windows copying is not enough, so it is only done into `GLYPHFORGE_FONT_DIR`

## Automation

- [Code Mode](ai-guide.md) in the app, in a shell and over MCP, with every action and full undo on error

*Limits:* no Python.
