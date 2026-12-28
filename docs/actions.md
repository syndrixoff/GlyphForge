# Actions

This page is generated: `glyphforge-codemode --actions > docs/actions.md`.

Each action works in three places: the **Actions** page of the app, `action("id", "values")` in Code Mode, and the MCP tool. `action_all` runs glyph actions on every glyph. Values are typed with spaces between them.

## Transform

| Action | Id | Values | Example | What it does |
|---|---|---|---|---|
| Move | `move` | `dx dy` | `10 0` | Move outlines and anchors by dx, dy units. |
| Scale | `scale` | `x% y%` | `110 110` | Scale outlines from the baseline origin. The advance width scales with x. |
| Rotate | `rotate` | `degrees` | `90` | Rotate counter-clockwise around the centre of the glyph. |
| Slant | `slant` | `degrees` | `10` | Slant to the right around the baseline. Negative leans left. |
| Flip horizontally | `flip_h` |  |  | Mirror left to right around the centre; contour direction is kept correct. |
| Flip vertically | `flip_v` |  |  | Mirror top to bottom around the centre; contour direction is kept correct. |
| Fit height | `fit_height` | `bottom top` | `0 700` | Scale and move vertically so the glyph fills bottom to top. |

## Contour

| Action | Id | Values | Example | What it does |
|---|---|---|---|---|
| Merge overlaps | `union` |  |  | Boolean union of all contours. Curves are kept, not redrawn. |
| Subtract top shape | `subtract` |  |  | Cut the last element (or the last contour) out of the rest. |
| Intersect with top shape | `intersect` |  |  | Keep only the area shared with the last element (or contour). |
| Exclude top shape | `exclude` |  |  | Keep the area covered by only one of the two shapes. |
| Add extremes | `extremes` |  |  | Add nodes at the horizontal and vertical extremes of curves. |
| Simplify | `simplify` | `tolerance` | `1` | Remove nodes that change the shape by at most this many units. |
| Balance handles | `balance` |  |  | Even out the two handles of each curve segment. |
| Harmonize | `harmonize` |  |  | Slide smooth nodes so curvature is equal on both sides. |
| Round coordinates | `round` | `grid` | `1` | Snap all nodes to a grid of this many units. |
| Quadratic to cubic | `to_cubic` |  |  | Convert TrueType curves to identical cubic curves. |
| Reverse direction | `reverse` |  |  | Reverse every contour. |
| Correct direction (TrueType) | `direction_tt` |  |  | Outer contours clockwise, holes counter-clockwise. |
| Correct direction (PostScript) | `direction_ps` |  |  | Outer contours counter-clockwise, holes clockwise. |
| Normalize start nodes | `start_node` |  |  | Start each contour at its lowest left node. |
| Match masters | `match_masters` | `master` |  | Repair masters that do not interpolate, against the default master or the one named: order, direction and start of contours, missing points, and lines where another master has a curve. No outline changes its look; what cannot be repaired is listed. |
| Redraw from other masters | `reinterpolate` | `master` |  | Draw the glyph in the named master again from its drawings in the others, at the place of that master on the axes. Past the last of them the change goes on in a straight line. Guides and sketches stay. |
| Close open contours | `close` |  |  | Close every open contour. |
| Fix safe audit findings | `audit_fix` |  |  | Repair what the outline audit finds without changing the shape: adds missing extremes, levels handles that are almost level, straightens slight kinks at smooth points, and removes doubled points and points inside straight lines. Masters stay compatible. The rest is counted and left alone. |
| Remove tiny contours | `remove_small` | `area` | `50` | Delete contours smaller than this area in square units. |

## Effect

| Action | Id | Values | Example | What it does |
|---|---|---|---|---|
| Embolden | `bold` | `dx dy` | `10 5` | Grow the shape by dx, dy on each side; the width grows by 2 dx. Negative values make it lighter. |
| Offset outline | `offset` | `units` | `10` | Move the outline outward (or inward when negative) without changing the width. |
| Outline effect | `inline` | `thickness` | `20` | Hollow the shape, leaving a line of this thickness. |
| Drop shadow | `shadow` | `dx dy` | `40 -40` | Add a shadow cut away from the shape. |
| Round corners | `round_corners` | `radius` | `20` | Round every corner node. |
| Ink traps | `ink_traps` | `depth width` | `24 14` | Cut ink traps into sharp inner corners. |

## Live filter

| Action | Id | Values | Example | What it does |
|---|---|---|---|---|
| Live weight | `live_weight` | `dx dy` | `10 10` | Move the outline outward (inward when negative) as a live filter: the drawing stays. The advance width is kept. |
| Live slant | `live_slant` | `degrees` | `12` | Slant as a live filter. |
| Live move of points | `live_delta` | `dx dy points…\|box=x0,y0,x1,y1` | `0 20 0.1 0.2` | Move points by a stored offset without changing the drawing. Name them as contour.node from 0 or give a box; the card in the app takes the selected points. |
| Live roughen | `live_roughen` | `size amount seed` | `60 8` | Break the outline into pieces about `size` long and push each point up to `amount` off it. The same seed gives the same edge, and every master gets the same number of points. |
| Live envelope | `live_envelope` | `top bottom` | `80 0` | Bend the top and the bottom edge of the box around the shape by these amounts; the same value twice makes an arc. |
| Live wave | `live_wave` | `height waves` | `30 1` | Push the shape up and down along a wave. |
| Live perspective | `live_perspective` | `x0 y0 x1 y1 x2 y2 x3 y3` | `0 0 0 0 -80 0 80 0` | Move the corners of the box around the shape (bottom left, bottom right, top right, top left) and draw the shape in perspective. |
| Live extrude | `live_extrude` | `dx dy` | `60 -60` | The shape and all it passes over when moved by dx, dy. Refused when the masters would no longer interpolate. |
| Live drop shadow | `live_shadow` | `dx dy` | `40 -40` | A shadow cut away from the shape, as a live filter. Refused when the masters would no longer interpolate. |
| Live round corners | `live_corners` | `radius smoothness` | `20 0.6` | Round every corner between two points as a live filter. |
| Live ink traps | `live_ink_traps` | `depth width angle` | `24 14` | Cut ink traps into corners sharper than the angle, as a live filter. |
| Live corner component | `live_corner_part` | `glyph contour.node…\|all scale=` | `_corner all` | Put the open path of another glyph on corners between straight lines: it is drawn with the corner at 0,0, from the y axis (on the incoming edge) to the x axis (on the outgoing one). `all` takes the corners that stick out. |
| Live skin | `live_skin` | `glyph [across up] [gap] [cut\|fill]` | `period 6 6 20 cut` | Repeat the drawing of another glyph over the box of the shape, so many times across and up, and cut it out of the shape or keep only what lies in both. Refused when the masters would no longer interpolate. |
| Live glue | `live_glue` | `radius [gap] [all]` |  | Join parts that overlap, or lie closer than `gap`, and fill the inner corners where they meet with curves of this radius. `all` rounds every inner corner. |
| Optical blur | `live_blur` | `radius threshold` | `20 0.5` | Round corners and close small notches: the shape is blurred and traced again where the threshold (0.05 to 0.95) of the ink is left. Less than 0.5 makes it bolder. Where the masters would no longer match, it is refused. |
| Live mesh | `live_mesh` | `columns rows [column.row:dx,dy…]` | `2 2` | Bend the shape by a grid of points over its box, 1 to 5 cells each way. Points count from 0 at the bottom left; in the app they are dragged on the canvas. |
| Move a mesh point | `live_mesh_move` | `filter column.row dx dy in=master` |  | Put a point of a live mesh this far from its place in the grid, in every master or in one. |
| Change a live filter | `live_set` | `number values… in=master` | `0 20 20` | Give filter `number` new values, in the order of its listing, in every master or in one. |
| Reorder live filters | `live_move` | `number to` | `1 0` | Filters run in their order. |
| Remove a live filter | `live_remove` | `number\|all` | `0` | Take one filter, or all, out of the glyph in every master. |
| Expand live filters | `live_expand` |  |  | Make the filtered shape the drawing and forget the filters. Components under a filter of the whole glyph become outlines. |
| List live filters | `live_list` | `in=master` |  | Number every filter of the glyph. With `element=N` the other actions of this group add to one element instead of the whole glyph. |

## Metrics

| Action | Id | Values | Example | What it does |
|---|---|---|---|---|
| Set width | `width` | `units` | `600` | Set the advance width. |
| Set left bearing | `lsb` | `units` | `50` | Set the left side bearing; the right one is kept. In a master with an italic angle, bearings are measured along the slant. |
| Set right bearing | `rsb` | `units` | `50` | Set the right side bearing. |
| Add to width | `add_width` | `units` | `10` | Widen by this amount, half on each side. |
| Centre in width | `center` |  |  | Centre the outline in its advance width. |
| Measure a line of text | `line_info` | `text` | `nono` | Shape the text as the exported font would: each glyph from the left with its place, width and side bearings, and the kerning pair before it. Change them with `lsb`, `rsb`, `width` and `kern`. Uses the default master. |
| Link metrics | `link` | `left\|right\|width formula in=master` | `left =n` | Keep a side or the width at a formula: `=n`, `=n+10`, `=\|n` (the opposite side of n), `=\|` (the opposite side of this glyph), `=o*0.9`, `=(n+o)/2`, `=n@200` (measured at that height). It is worked out in each master and again whenever its sources change. With `in=` it counts in one master only. |
| Unlink metrics | `unlink` | `left\|right\|width\|all in=master` | `all` | Forget the formulas; the numbers stay. |
| Update links | `update_links` |  |  | Work out formulas and recipes now, also those that were out of date when the file was opened. |

## Glyph

| Action | Id | Values | Example | What it does |
|---|---|---|---|---|
| Decompose components | `decompose` |  |  | Turn components into editable outlines. |
| Build accented glyph | `compose` | `character` |  | Build an accented letter such as é from its base and mark. `latin1`, `latin` or `all` builds every one the font has parts for. The glyph keeps its recipe and follows its parts. |
| Build from a recipe | `recipe` | `base+mark+...` | `A+acutecomb` | Build the glyph from others, placed by anchors, and rebuild it whenever they change, until it is edited by hand. Its own outlines are replaced. Without a value the components it has become the recipe; `none` ends it and keeps the drawing. |
| Add top and bottom anchors | `auto_anchors` | `missing` |  | Place `top` and `bottom` anchors at the centre of the outline. With `missing`, anchors that are there stay. |
| Add ligature anchors | `ligature_anchors` | `missing\|all\|list` | `missing` | Make `top_1`, `top_2` and so on for a ligature such as `f_i` from the anchors of its letter components, or of the letters its name lists. `missing` keeps the anchors that are there, `all` replaces them, `list` only says what they would be. |
| Add ligature carets | `ligature_carets` | `missing\|all\|none` | `missing` | Let the text cursor stand between the letters of a ligature such as `f_i`: anchors `caret_1`, `caret_2`, halfway between the letters, which exports write to `GDEF`. Drag them like other anchors. `none` removes them. |
| Keep components on anchors | `component_align` | `on\|off\|list component` | `off acutecomb` | A component that sits on an anchor follows it when the glyphs change. `off` leaves the component (all of them without a name, `acutecomb#2` the second) where it is and ends a recipe; `on` puts it back on the nearest anchor; `list` says which follow. |
| Export glyph | `export_glyph` | `on\|off` | `off` | `off` leaves the glyph out of compiled fonts, such as a part that others are made of; they get its outlines. `on` puts it back. Kept in UFO and Glyphs files. |
| Name in fonts | `production_name` | `name\|auto` | `uni0041` | The name the glyph has in compiled fonts. `auto` keeps its own name, or makes one from the code point where a font cannot hold it, so `beh-ar.init` becomes `uni0628.init`. |
| List shapes | `list_shapes` | `[in=master]` |  | The shapes of a glyph, the lowest first: number, name, what it is, hidden, locked. The other shape actions take these numbers. |
| Show or hide a shape | `show_shape` | `shape\|all on\|off [in=master]` | `0 on` | A hidden shape stays in the glyph and is left out of the canvas, proofs and fonts. Like all shape actions it works in every master with the same shapes; in= says whose numbers are meant. |
| Lock or unlock a shape | `lock_shape` | `shape\|all on\|off [in=master]` | `0 on` | A locked shape shows and is exported, but its points cannot be picked or changed. |
| Move a shape in the list | `move_shape` | `shape up\|down\|top\|bottom\|place [in=master]` |  | Change the order of the shapes. |
| Rename a shape | `rename_shape` | `shape name [in=master]` |  | Give a shape a name. |
| Duplicate a shape | `duplicate_shape` | `shape [dx dy] [in=master]` |  | A copy above the shape, moved by dx dy. |
| Remove a shape | `remove_shape` | `shape [in=master]` |  | Delete a shape in every master. |
| Split a shape | `split_shape` | `shape [in=master]` |  | Every outline of the shape, with the counters inside it, becomes a shape of its own. |
| Join shapes | `join_shapes` | `shape shape… [in=master]` |  | Make one shape of several. Their outlines stay as they are. |
| Make a shape of contours | `make_shape` | `contour… [in=master]` |  | Take contours out of their shapes into a new one. |
| Add guide | `add_guide` | `font\|glyph x y angle [name]` | `glyph 0 500 0` | Add a guide through x y, for the whole font or for the chosen glyphs. 0 is level, 90 upright, any other angle runs counter-clockwise from level. |
| Remove guides | `remove_guide` | `font\|glyph name\|all` |  | Remove the guides with this name, or all, of the font or of the chosen glyphs. |
| List guides | `list_guides` |  |  | The guides of the font and of the chosen glyphs in every master. |
| Set anchor | `set_anchor` | `name [x y]` | `top 300 700` | Add or move an anchor in every master. Without x and y it goes where it fits: over or under the middle of the drawing, along the slant of an italic, as high as glyphs of the same height have it. |
| Copy anchors | `copy_anchors` | `glyph [anchors…]` |  | Take the anchors of another glyph, or only those named, in every master. They keep their height and their distance from the middle of the drawing. |
| Remove anchors | `clear_anchors` |  |  | Delete all anchors. |
| Rename anchor | `rename_anchor` | `old new` |  | Rename one anchor in every master. |
| Remove one anchor | `remove_anchor` | `name` |  | Delete one anchor in every master. |
| List attached marks | `attached_marks` | `master` |  | For each anchor, the marks that hang from it and where, or for a mark the letters it hangs on. |
| Add component | `add_component` | `glyph [x y]` |  | Add a glyph as a component, in every master: at x y, else on the anchor it fits. |
| Move component | `move_component` | `component [to] x y [in=master]` |  | Move a component by x y, or with `to` put it there. `acutecomb#2` is the second acutecomb. |
| Remove component | `remove_component` | `component` |  | Delete a component in every master. Marks stacked on it settle down. |
| Derive scaled copy | `derive` | `new_name scale% dy` | `one.sups 60 300` | Make a new glyph from this one, scaled and raised: superiors, inferiors, small caps. |
| Duplicate glyph | `duplicate` | `new_name` | `a.alt` | Copy this glyph under a new name. |
| New glyph | `new_glyph` | `name width` | `a.new 600` | Create an empty glyph. |
| Add missing glyphs | `add_glyphs` | `characters\|U+0E01-U+0E3A\|names\|latin1` |  | Add every glyph of the list that the font lacks. Accented letters are built from their parts where it has them; the rest are empty. |
| Copy glyphs from a font | `copy_glyphs` | `file \| glyphs…\|* replace` |  | Copy glyphs from another font file, scaled to this em, each master from the one that answers to it, with the glyphs their components need. `*` takes all that this font lacks. `replace` at the end draws over glyphs that are here. |
| Place a component on the axes | `component_location` | `base axis=value... [in=master]` | `A wght=700` | Draw a component from another place on the axes than the glyph holding it. The axes are those of the font or those of the base glyph (`glyph_axis`), the latter also for one master with `in=`. `A#2` is the second component of A. No values removes that. |
| Set glyph axis | `glyph_axis` | `name min default max` | `width 0 0 100` | Give the glyph an axis of its own, or change its range. Where the glyph is used as a component, `component_location` sets the value. The masters are drawn at the default. |
| Draw at a place on the glyph axes | `glyph_place` | `axis=value... [in=master]` | `width=100` | Add a drawing of the glyph at this place, starting from the shape it has there. It is a layer such as `Regular @ width=100`, in every full master or in one. |
| Remove drawing on the glyph axes | `remove_glyph_place` | `axis=value... [in=master]` | `width=100` | Delete the drawing at this place. |
| Rename glyph axis | `rename_glyph_axis` | `old new` |  | Rename an axis of the glyph, also in the components that use it. |
| Remove glyph axis | `remove_glyph_axis` | `name` |  | Delete an axis of the glyph and the drawings along it. |
| Set vertical metrics | `vertical` | `height origin [master]` | `1000 880` | Advance height and top origin for vertical text, in every master or in one. `none` removes them. |
| Rename glyph | `rename` | `new_name` |  | Rename this glyph in kerning, classes and components too. Not available when imported features use it. |
| Delete glyph | `delete_glyph` |  |  | Remove this glyph from the font. |
| Set code points | `unicode` | `hex...` | `0041` | Set the Unicode values, or `none`. |
| Colour label | `label` | `colour` | `red` | Mark the glyph in the Font Map: red, orange, yellow, green, blue, purple, grey or none. Search for `label:red` to list them. |
| Add tags | `tag_add` | `tag, tag… [where search]` | `needs review` | Put free words on the glyph, with commas between them. With `where` and a search such as `where script:arabic width:>600`, the glyphs found get them instead. |
| Remove tags | `tag_remove` | `tag, tag…\|* [where search]` | `*` | Take words off the glyph; `*` takes all. |
| Save Font Map filter | `save_filter` | `name = conditions` | `To review = tag:"needs review"` | Keep a search as a filter of the Font Map. Conditions: `name:*.sc`, `script:arabic`, `tag:text`, `colour:red`, `width:>600`, `width:400..600`, `issue:any`, `filter:name`; all must hold, `not` turns one round, `or` stands between groups. |
| Remove Font Map filter | `remove_filter` | `name` |  | Forget a saved filter; the glyphs stay as they are. |
| Accept the proposed outlines | `accept_proposal` |  |  | Make the proposed change. Refused when the glyph changed since it was proposed. |
| Discard the proposed outlines | `discard_proposal` |  |  | Drop the proposal and keep the glyph. |
| Next waiting proposal | `next_proposal` |  |  | Go to the next glyph with a proposal that waits, by glyph name and around the end. |
| Previous waiting proposal | `previous_proposal` |  |  | Go to the glyph before, with a proposal that waits. |
| Add a ball | `metaball` | `x y radius [strength]` | `300 300 120` | Balls run into each other and are traced to one outline. A strength below 0 carves. |
| Change a ball | `metaball_change` | `number x y radius [strength]` | `1 300 300 120` | Move or resize a ball, counted from 1, in every master. |
| Remove a ball | `metaball_remove` | `number` | `1` | Take a ball out, counted from 1. |
| Keep the ball outline | `metaball_freeze` |  |  | Forget the balls; the outline stays and can be edited freely. |
| Import vector artwork | `import_svg` | `height\|frame=height\|own bottom path in=master` | `700 0 artwork.svg` | Add the shapes of an SVG, PDF, Illustrator (.ai) or EPS file as editable outlines, the ink scaled to a height and standing on `bottom`. `frame=1000` scales the drawing area instead, so the icons of a set keep their sizes; `own` takes one unit of the file as one font unit. `logo.pdf#2` is the second page. Strokes become shapes, and white shapes of page files cut into what lies below. Text, pictures, gradients and whatever else is left out is named. Goes into every master unless one is given. |
| Bitmap font as background | `background_bdf` | `path.bdf replace` |  | Put the bitmaps of a BDF font behind the glyphs of the same code point or name, to draw over. Glyphs that have a picture keep it unless `replace` is added. Backgrounds are never exported. |
| Remove background image | `clear_background` |  |  | Take away the picture behind the glyph. |
| Clear outlines | `clear` |  |  | Remove all outlines of the glyph. |
| Save glyph snapshot | `snapshot_save` | `name in=Master` | `v1` | Keep the drawing of this glyph under a name, inside the font: .gforge and all source files keep it, compiled fonts when `export_snapshots` says so. All masters, or one with in=. |
| Restore glyph snapshot | `snapshot_restore` | `name in=Master` | `v1` | Bring back a drawing kept with Save glyph snapshot, in all its masters or in one. |
| List glyph snapshots | `snapshot_list` |  |  | The snapshots kept in the glyph and their masters. |
| Delete glyph snapshot | `snapshot_delete` | `name in=Master` | `v1` | Remove a snapshot from the glyph. |

## Sketch

| Action | Id | Values | Example | What it does |
|---|---|---|---|---|
| Add sketch line | `sketch_line` | `width path\|x,y… in=master` | `40 M 100 0 C 100 300 400 400 400 700` | Draw a pencil line on the sketch layer, which is never exported. Give a path (`M x y L x y C …`, `Z` closes it), or points `x,y` along a freehand line, which are smoothed. Width 0 is a thin guide line. |
| Outline to sketch | `sketch_from_outline` | `in=master` |  | Copy the outline of the glyph to the sketch layer, to draw over it. |
| Sketch to outline | `sketch_to_outline` | `in=master` |  | Add the sketch to the outlines: lines become shapes of their width with round ends, closed lines of width 0 become filled shapes. The sketch stays. |
| Clear sketch | `sketch_clear` | `in=master` |  | Remove every line of the sketch layer. |

## Kerning

| Action | Id | Values | Example | What it does |
|---|---|---|---|---|
| Set kerning pair | `kern` | `left right value master` | `A V -60` | Set a pair of glyphs or groups; 0 removes it, or keeps a 0 that overrides a group. Without a master the value is for all masters that have none of their own. |
| Add to kerning group | `kern_group` | `name glyphs` |  | Put glyphs into a group, made if there is none: `O O Oacute`. Kern it as `@O`. |
| Take out of kerning group | `kern_group_remove` | `name glyphs` |  | Take glyphs out of a group. |
| Rename kerning group | `kern_group_rename` | `old new` |  | Give a group another name; its pairs follow. |
| Delete kerning group | `kern_group_delete` | `name` |  | Remove a group and the pairs that name it. |
| Scale all kerning | `kern_scale` | `percent` | `90` | Multiply every kerning value. |
| Remove small pairs | `kern_prune` | `units` | `3` | Delete pairs whose value is at most this large. |
| Build mark features | `mark_features` |  |  | Make the `mark` and `mkmk` features from anchors: `top` on a base takes marks with `_top`; `top_1`, `top_2` are the parts of a ligature. Letters with `entry` and `exit` get `curs`, which hangs each on the one before. |
| Build joining features | `joining_features` |  |  | Make `isol`, `fina`, `medi`, `init` and the lam-alef ligatures (`rlig`) for Arabic, Syriac, N'Ko and other joining scripts from glyph names such as `beh-ar.init`, `uni0628.medi` or `lam_alef-ar.fina`, and from Arabic presentation forms. Rules that are there already stay. |

## Hinting

| Action | Id | Values | Example | What it does |
|---|---|---|---|---|
| Automatic hints to edit | `autohint` | `master` |  | Write the automatic stem hints into the glyph, so that you can change them. Hints in a glyph replace the automatic ones. |
| Add hint | `add_hint` | `h\|v position width\|top\|bottom master` | `h 0 80` | Hint a horizontal (h) or vertical (v) stem, or a single top or bottom edge. Without a master it goes into all of them. |
| Remove hint | `remove_hint` | `h\|v position master` | `h 0` | Remove the hints that have an edge at this position. |
| Back to automatic hints | `clear_hints` | `master` |  | Remove the hints set by hand; the glyph is hinted automatically again. |
| Alignment zones | `zones` | `master flat,overshoot...` | `0,-10 500,510 700,710` | Heights that line up on screen, each with its overshoot. `auto` measures them at every export, `measure` writes the measured ones down for editing. |
| Standard stems | `stems` | `master horizontal vertical` | `80 90` | Usual thickness of horizontal and vertical stems, or `auto`. |

## Instructions

| Action | Id | Values | Example | What it does |
|---|---|---|---|---|
| Automatic instructions to edit | `tt_auto` |  |  | Write the automatic TrueType instructions into the font: control values, fpgm, prep and a program for every glyph. From then on they are used as they are. |
| Set glyph instructions | `tt_glyph` | `instructions` | `PUSH 0; MDAP[rnd]; IUP[y]` | Replace the program of a glyph. Instructions stand on lines of their own or apart by `;`, such as `PUSH 3 5` or `MIRP[rp0,min,rnd,black]`. |
| Set font program | `tt_program` | `fpgm\|prep instructions` | `prep PUSH 511; SCANCTRL` | Replace the program with the functions (fpgm) or the one that runs at every size (prep). |
| Set control value | `tt_cvt` | `number value master` | `0 700` | Change a control value, or add one with the next free number. With a master the value is only changed there. |
| Keep instructions for new outline | `tt_accept` |  |  | Use a program again after points were added or removed. Check the point numbers first. |
| Remove glyph instructions | `tt_clear` |  |  | Leave the glyph without a program. |
| Back to automatic hinting | `tt_clear_all` |  |  | Forget all TrueType instructions of the font; it is hinted automatically again. |
| Hint commands from automatic hints | `tt_hints_auto` | `both` |  | Turn the automatic TrueType hints of a glyph into commands that you can change: align, link, double, between, delta. With `both` its vertical stems get commands too. Commands replace the instructions of the glyph at export. |
| Add hint command | `tt_hint` | `command` | `align y 0.0 zone` | Points are contour.node from 0 (`get_tt_hints` lists them) or their place such as 120,700. `align y POINT zone\|grid\|up\|down\|half\|keep`; `link y FROM TO auto\|stem\|own\|free\|level` sets a distance, `stem` is the standard stem and `auto` takes it where it is near; `double y A B` rounds a stem around its middle; `between y A B POINT round\|smooth`; `delta y POINT 12-14,17 +0.5 middle\|final` moves a point at those sizes, before or after the rest of the outline follows. `x` works along the line. `cvt=N` names a control value. Several commands stand apart by `;`. |
| Change hint command | `tt_set_hint` | `number command` | `0 align y 0.0 grid` | Put another command in the place of one. Commands count from 0. |
| Move hint command | `tt_move_hint` | `number to` | `1 0` | Change the order. Commands that place a point always run before those that start from it. |
| Remove hint commands | `tt_unhint` | `number…\|all` | `0` | Without any left the glyph is hinted as before. |

## Colour

| Action | Id | Values | Example | What it does |
|---|---|---|---|---|
| Split into colour layers | `color_split` |  |  | Turn every shape of the glyph into a colour layer with a glyph and a colour of its own. |
| Add colour layer | `color_add` | `glyph colour` | `E #e5484d` | Put another glyph on top as a colour layer. A colour is #rrggbb, #rrggbbaa, the number of a palette colour, or `text`. |
| Set layer colour | `color_set` | `layer colour` | `0 #3e63dd` | Colour one layer. Layers count from 0 at the bottom. Add /0.5 to a colour to make it half see-through. |
| Set layer gradient | `color_gradient` | `layer kind colours…` | `0 linear #ffd60a #e5484d` | Paint one layer with a gradient: `linear`, `radial` or `sweep`, then two or more colours, each with an optional position, such as `#ffd60a@0.3`. Optional: `from=x,y` `to=x,y` `r0=` `r1=` (circles), `center=x,y` `start=` `end=` (degrees), `extend=pad`, `repeat` or `reflect`, `warp=a,b,c,d,e,f`. Without them the gradient fills the shape. |
| Place colour layer | `color_place` | `layer x y` | `0 20 0` | Move one layer without changing its glyph. Six numbers (xx yx xy yy dx dy) also scale, turn or slant it; the layer number alone puts it back. |
| Vary paint in a master | `color_vary` | `layer settings… in=master` | `0 to=0,900 in=Black` | Change the numbers of one layer's paint in one master only; a variable font moves between them. Settings: `from=x,y` `to=x,y` `r0=` `r1=` `center=x,y` `start=` `end=`, `warp=` and `place=` (six numbers), `stops=0,0.4,1` (every colour position), `alphas=1,0.5` (every opacity) and `opacity=` of a group. `in=` with the master comes last. Without settings the master goes back to the common paint. The kind of paint and its colours are the same in every master. |
| Fade layers together | `color_group` | `first last opacity%` | `0 1 60` | Make neighbouring layers see-through as one picture. 100 undoes it. |
| Move colour layer | `color_move` | `layer to` | `0 1` | Change the order of the layers. |
| Remove colour layer | `color_remove` | `layer` | `0` | Take one layer away; its glyph stays in the font. |
| Remove colours of the glyph | `color_clear` |  |  | Take all colour layers away. |
| Set palette colour | `palette_color` | `palette number #rrggbb` | `0 0 #3e63dd` | Change a colour; the number after the last one adds it to every palette. Palettes and colours count from 0. |
| Add palette | `palette_add` |  |  | Add a palette, a copy of the first one, for example for dark backgrounds. |
| Remove palette | `palette_remove` | `palette` |  | Delete a palette. |
| Remove palette colour | `palette_remove_color` | `number` |  | Delete a colour that no layer uses from every palette. |
| Set layer blend mode | `color_blend` | `layer mode` | `0 multiply` | How a colour layer mixes with the layers below it in the glyph: normal, multiply, screen, overlay, darken, lighten, difference, hue and the other modes of COLR version 1. |
| Picture of a glyph | `color_bitmap` | `add ppem x y file` |  | Put a PNG, JPEG or TIFF picture on the glyph for one size in pixels: `add 128 picture.png`, with its place `add 128 0 -20 picture.png`, or `remove 128`. Exported as sbix. |
| Remove all colours | `color_clear_all` |  |  | Remove every colour layer, palette and imported colour table from the font. |

## Variation

| Action | Id | Values | Example | What it does |
|---|---|---|---|---|
| Set axis | `axis` | `tag min default max name` | `wght 100 400 900 Weight` | Add an axis, or change its range and name. |
| Add master | `add_master` | `name axis=value...` | `Medium wght=500` | Add a master at this location, filled with the interpolated design. |
| Add master for a few glyphs | `add_partial_master` | `name axis=value...` | `Medium wght=500` | Add an empty master. Glyphs drawn in it (`add_layer`) use it; metrics, kerning and all other glyphs keep following the full masters. |
| Draw glyph in a master | `add_layer` | `glyph master` |  | Give a glyph a drawing of its own in a master that lacks it, starting from the shape it has there anyway. |
| Take glyph out of a master | `remove_layer` | `glyph master` |  | Delete the drawing of a glyph in one master; there it follows the other masters again. |
| Master for a few glyphs | `partial_master` | `on\|off master` |  | On: metrics, kerning and hinting at this place come from the other masters. Off: the master counts for the whole font. |
| Remove master | `remove_master` | `name` |  | Delete a master and its layers from every glyph. |
| Rename master | `rename_master` | `old = new` |  | Give a master another name; its drawings, kerning, hints and links follow. |
| Remove axis | `remove_axis` | `tag` |  | Take an axis out of the font. What lies at its default stays; masters, instances and glyph swaps elsewhere on it are deleted. |
| Set axis map | `axis_map` | `tag user=design…\|none` | `wght 500=460` | Bend an axis (`avar`): at the value on the left the font looks as it would at the value on the right without the map. Ends and default stay. `none` makes it even. |
| Swap glyph along an axis | `bracket` | `glyph axis min max [axis min max ...] source` | `dollar wght 600 900 dollar.alt` | Between min and max the glyph takes the shape of the source glyph (a bracket layer). With several axes every range must hold. |
| Remove glyph swaps | `remove_brackets` | `glyph` | `dollar` | Delete the bracket layers of a glyph. |
| Add named instance | `add_instance` | `name axis=value...` | `SemiBold wght=600` | Name a location for style menus and static export. |
| Remove named instance | `remove_instance` | `name` |  | Forget a named instance. |
| Style names from instances | `stat_auto` |  |  | Forget the style names (`STAT`) that the font was opened with; exports then make them from the named instances and masters. |
| Export static fonts | `export_instances` | `folder` |  | Write every named instance as a hinted TTF into a folder. |
| Save export profile | `save_profile` | `name = formats:… instances:…\|masters:… folder:… page:yes hinted:no` | `Web = formats:woff2 instances:all folder:web page:yes` | Keep a named set of exports, written together. Formats: ttf otf woff woff2 pfb pfa, and variable vf-ttf vf-otf vf-woff vf-woff2. `instances:` or `masters:` take `all` or names with commas between them. `page:yes` adds an HTML page and a style sheet for the web fonts. |
| Remove export profile | `remove_profile` | `name` |  | Forget a named set of exports; files stay. |
| Export a profile | `export_profile` | `name[, folder]` |  | Write all files of an export profile. When one of them fails, none is written. |

## Proof

| Action | Id | Values | Example | What it does |
|---|---|---|---|---|
| Proof as PDF | `proof_pdf` | `path.pdf size options in=master \| text` | `proof.pdf 36 waterfall \| Hamburgefonstiv` | Write text as PDF pages with vector outlines. Options: features such as `ss01 -liga`, `lang=ar`, `script=arabic`, `waterfall` or `waterfall=12,24,48`, `page=a4` (a3, a5, letter, 400x300), `landscape`, `palette=1`. Without a text it shows a sample of the language, the script, or all scripts of the font. |
| Print a proof | `print_proof` | `size options in=master \| text` |  | Send the pages that Proof as PDF would write to the system print command (`lp`, or `GLYPHFORGE_PRINT_COMMAND`). Prints only when this action is run. |
| Export BDF bitmap fonts | `export_bdf` | `sizes folder in=master` |  | Write a BDF bitmap font for each pixel size, such as `12 16 24`, from the outlines: no hinting, and no kerning, features or colours. |
| Install for testing | `install_test` | `all\|variable in=master` |  | Build the master on the canvas (or `all` instances, or the `variable` font) as TrueType and copy it into your font folder (or `GLYPHFORGE_FONT_DIR`), in a folder of its own, `glyphforge-test`. |
| Remove test fonts | `uninstall_test` |  |  | Remove the fonts that Install for testing copied. |

## Font info

| Action | Id | Values | Example | What it does |
|---|---|---|---|---|
| Family name | `family` | `text` |  | The font family name. |
| Designer | `designer` | `text` |  | Who designed the font. |
| Version | `version` | `text` | `1.000` | Version number, such as 1.002. |
| Copyright | `copyright` | `text` |  | The copyright notice. |
| Trademark | `trademark` | `text` |  | The trademark notice. |
| Manufacturer | `manufacturer` | `text` |  | Who publishes the font. |
| Maker site | `manufacturer_url` | `address` |  | Web address of the manufacturer. |
| Designer site | `designer_url` | `address` |  | Web address of the designer. |
| Licence | `license` | `text` |  | The licence the font comes under. |
| Licence site | `license_url` | `address` |  | Web address of the licence. |
| Description | `description` | `text` |  | A few words on the font. |
| Sample text | `sample_text` | `text` |  | Text that programs may show as a sample. |
| Vendor ID | `vendor_id` | `up to 4 letters` |  | The registered ID of the foundry. Leave empty for none. |
| Embedding | `embedding` | `right` | `installable` | What documents may do with the font: installable, restricted, preview or editable, and also no-subsetting and bitmap-only. |
| Design grid | `grid` | `units parts` | `100 10` | Lines every so many units, each step in this many parts (1 when left out). Points snap to the parts, and the grid button of Glyph Studio shows them. `auto` goes back to 10 units. |
| Ascender | `ascender` | `units master` |  | Typographic ascender of every master. |
| Descender | `descender` | `units master` |  | Typographic descender (negative). |
| Line gap | `line_gap` | `units` | `0` | Extra space between lines. |
| Apple lines | `hhea` | `ascender descender gap` |  | Line metrics that macOS and most browsers read (hhea). `auto` follows the ascender, descender and line gap above. |
| Windows lines | `win` | `ascent descent` |  | Windows cuts off what is above or below; both are positive. `auto` follows the ascender and descender. |
| Typo metrics | `typo_metrics` | `yes\|no` | `yes` | Ask Windows to space lines by the ascender, descender and line gap instead of its own two values. |
| Production names | `production_names` | `yes\|no` | `no` | `yes` renames glyphs in compiled fonts whose names a font cannot hold, and uses the names set for glyphs; `no` keeps the names of the project. |
| Overlaps in static fonts | `export_overlaps` | `remove\|keep` | `keep` | `remove`, the usual setting, merges shapes that run into one another in static fonts; the drawing keeps them. Variable fonts always keep them and mark them as overlapping. Glyphs with instructions of their own stay as drawn. |
| Contour directions in fonts | `export_directions` | `fix\|keep` | `keep` | `fix`, the usual setting, turns outlines around in compiled fonts where needed, so that outer contours run clockwise in TrueType and counter-clockwise in PostScript outlines. What is filled does not change. |
| Snapshots in fonts | `export_snapshots` | `yes\|no` | `yes` | `yes` puts the snapshots of the glyphs into compiled fonts too, for opening them here again; anyone who has the font could read those older drawings. `no`, the usual setting, leaves them out. .gforge and source files always keep them. |
| Cap height | `cap_height` | `units master` |  | Height of capital letters. |
| x-height | `x_height` | `units master` |  | Height of lowercase letters. |
| Italic angle | `italic_angle` | `degrees master` | `0` | Negative for a right-leaning italic. Side bearings are then measured along the slant, at half the x-height. |
| Underline | `underline` | `position thickness` | `-100 50` | Underline position and thickness. |
| Vertical line metrics | `vertical_line` | `ascender descender line_gap` | `500 -500 0` | Room to the right and left of the middle of a vertical line (`vhea`), and the gap between lines. `auto` is half the em to each side. |
| Units per em | `upm` | `units` | `1000` | Change the em size and scale the whole font to match. |
