//! The action list: one table of named operations with typed-in values. The Actions page,
//! Code Mode, the MCP bridge and `docs/actions.md` all use this list.

use crate::boolean::{boolean_contours, BoolOp};
use crate::contour_ops as ops;
use crate::model::{Anchor, Contour, Element, FontProject, Glyph, GlyphLayer, Pt};
use std::collections::BTreeMap;

pub struct Action {
    pub id: &'static str,
    pub group: &'static str,
    pub title: &'static str,
    /// Names of the values, separated by spaces; empty when the action takes none.
    pub params: &'static str,
    pub default: &'static str,
    pub help: &'static str,
}

const fn a(group: &'static str, id: &'static str, title: &'static str, params: &'static str, default: &'static str, help: &'static str) -> Action {
    Action { id, group, title, params, default, help }
}

pub const ACTIONS: &[Action] = &[
    a("Transform", "move", "Move", "dx dy", "10 0", "Move outlines and anchors by dx, dy units."),
    a("Transform", "scale", "Scale", "x% y%", "110 110", "Scale outlines from the baseline origin. The advance width scales with x."),
    a("Transform", "rotate", "Rotate", "degrees", "90", "Rotate counter-clockwise around the centre of the glyph."),
    a("Transform", "slant", "Slant", "degrees", "10", "Slant to the right around the baseline. Negative leans left."),
    a("Transform", "flip_h", "Flip horizontally", "", "", "Mirror left to right around the centre; contour direction is kept correct."),
    a("Transform", "flip_v", "Flip vertically", "", "", "Mirror top to bottom around the centre; contour direction is kept correct."),
    a("Transform", "fit_height", "Fit height", "bottom top", "0 700", "Scale and move vertically so the glyph fills bottom to top."),
    a("Contour", "union", "Merge overlaps", "", "", "Boolean union of all contours. Curves are kept, not redrawn."),
    a("Contour", "subtract", "Subtract top shape", "", "", "Cut the last element (or the last contour) out of the rest."),
    a("Contour", "intersect", "Intersect with top shape", "", "", "Keep only the area shared with the last element (or contour)."),
    a("Contour", "exclude", "Exclude top shape", "", "", "Keep the area covered by only one of the two shapes."),
    a("Contour", "extremes", "Add extremes", "", "", "Add nodes at the horizontal and vertical extremes of curves."),
    a("Contour", "simplify", "Simplify", "tolerance", "1", "Remove nodes that change the shape by at most this many units."),
    a("Contour", "balance", "Balance handles", "", "", "Even out the two handles of each curve segment."),
    a("Contour", "harmonize", "Harmonize", "", "", "Slide smooth nodes so curvature is equal on both sides."),
    a("Contour", "round", "Round coordinates", "grid", "1", "Snap all nodes to a grid of this many units."),
    a("Contour", "to_cubic", "Quadratic to cubic", "", "", "Convert TrueType curves to identical cubic curves."),
    a("Contour", "reverse", "Reverse direction", "", "", "Reverse every contour."),
    a("Contour", "direction_tt", "Correct direction (TrueType)", "", "", "Outer contours clockwise, holes counter-clockwise."),
    a("Contour", "direction_ps", "Correct direction (PostScript)", "", "", "Outer contours counter-clockwise, holes clockwise."),
    a("Contour", "start_node", "Normalize start nodes", "", "", "Start each contour at its lowest left node."),
    a("Contour", "match_masters", "Match masters", "master", "", "Repair masters that do not interpolate, against the default master or the one named: order, direction and start of contours, missing points, and lines where another master has a curve. No outline changes its look; what cannot be repaired is listed."),
    a("Contour", "reinterpolate", "Redraw from other masters", "master", "", "Draw the glyph in the named master again from its drawings in the others, at the place of that master on the axes. Past the last of them the change goes on in a straight line. Guides and sketches stay."),
    a("Contour", "close", "Close open contours", "", "", "Close every open contour."),
    a("Contour", "audit_fix", "Fix safe audit findings", "", "", "Repair what the outline audit finds without changing the shape: adds missing extremes, levels handles that are almost level, straightens slight kinks at smooth points, and removes doubled points and points inside straight lines. Masters stay compatible. The rest is counted and left alone."),
    a("Contour", "remove_small", "Remove tiny contours", "area", "50", "Delete contours smaller than this area in square units."),
    a("Effect", "bold", "Embolden", "dx dy", "10 5", "Grow the shape by dx, dy on each side; the width grows by 2 dx. Negative values make it lighter."),
    a("Effect", "offset", "Offset outline", "units", "10", "Move the outline outward (or inward when negative) without changing the width."),
    a("Effect", "inline", "Outline effect", "thickness", "20", "Hollow the shape, leaving a line of this thickness."),
    a("Effect", "shadow", "Drop shadow", "dx dy", "40 -40", "Add a shadow cut away from the shape."),
    a("Effect", "round_corners", "Round corners", "radius", "20", "Round every corner node."),
    a("Effect", "ink_traps", "Ink traps", "depth width", "24 14", "Cut ink traps into sharp inner corners."),
    a("Live filter", "live_weight", "Live weight", "dx dy", "10 10", "Move the outline outward (inward when negative) as a live filter: the drawing stays. The advance width is kept."),
    a("Live filter", "live_slant", "Live slant", "degrees", "12", "Slant as a live filter."),
    a("Live filter", "live_delta", "Live move of points", "dx dy points…|box=x0,y0,x1,y1", "0 20 0.1 0.2", "Move points by a stored offset without changing the drawing. Name them as contour.node from 0 or give a box; the card in the app takes the selected points."),
    a("Live filter", "live_roughen", "Live roughen", "size amount seed", "60 8", "Break the outline into pieces about `size` long and push each point up to `amount` off it. The same seed gives the same edge, and every master gets the same number of points."),
    a("Live filter", "live_envelope", "Live envelope", "top bottom", "80 0", "Bend the top and the bottom edge of the box around the shape by these amounts; the same value twice makes an arc."),
    a("Live filter", "live_wave", "Live wave", "height waves", "30 1", "Push the shape up and down along a wave."),
    a("Live filter", "live_perspective", "Live perspective", "x0 y0 x1 y1 x2 y2 x3 y3", "0 0 0 0 -80 0 80 0", "Move the corners of the box around the shape (bottom left, bottom right, top right, top left) and draw the shape in perspective."),
    a("Live filter", "live_extrude", "Live extrude", "dx dy", "60 -60", "The shape and all it passes over when moved by dx, dy. Refused when the masters would no longer interpolate."),
    a("Live filter", "live_shadow", "Live drop shadow", "dx dy", "40 -40", "A shadow cut away from the shape, as a live filter. Refused when the masters would no longer interpolate."),
    a("Live filter", "live_corners", "Live round corners", "radius smoothness", "20 0.6", "Round every corner between two points as a live filter."),
    a("Live filter", "live_ink_traps", "Live ink traps", "depth width angle", "24 14", "Cut ink traps into corners sharper than the angle, as a live filter."),
    a("Live filter", "live_corner_part", "Live corner component", "glyph contour.node…|all scale=", "_corner all", "Put the open path of another glyph on corners between straight lines: it is drawn with the corner at 0,0, from the y axis (on the incoming edge) to the x axis (on the outgoing one). `all` takes the corners that stick out."),
    a("Live filter", "live_skin", "Live skin", "glyph [across up] [gap] [cut|fill]", "period 6 6 20 cut", "Repeat the drawing of another glyph over the box of the shape, so many times across and up, and cut it out of the shape or keep only what lies in both. Refused when the masters would no longer interpolate."),
    a("Live filter", "live_glue", "Live glue", "radius [gap] [all]", "", "Join parts that overlap, or lie closer than `gap`, and fill the inner corners where they meet with curves of this radius. `all` rounds every inner corner."),
    a("Live filter", "live_blur", "Optical blur", "radius threshold", "20 0.5", "Round corners and close small notches: the shape is blurred and traced again where the threshold (0.05 to 0.95) of the ink is left. Less than 0.5 makes it bolder. Where the masters would no longer match, it is refused."),
    a("Live filter", "live_mesh", "Live mesh", "columns rows [column.row:dx,dy…]", "2 2", "Bend the shape by a grid of points over its box, 1 to 5 cells each way. Points count from 0 at the bottom left; in the app they are dragged on the canvas."),
    a("Live filter", "live_mesh_move", "Move a mesh point", "filter column.row dx dy in=master", "", "Put a point of a live mesh this far from its place in the grid, in every master or in one."),
    a("Live filter", "live_set", "Change a live filter", "number values… in=master", "0 20 20", "Give filter `number` new values, in the order of its listing, in every master or in one."),
    a("Live filter", "live_move", "Reorder live filters", "number to", "1 0", "Filters run in their order."),
    a("Live filter", "live_remove", "Remove a live filter", "number|all", "0", "Take one filter, or all, out of the glyph in every master."),
    a("Live filter", "live_expand", "Expand live filters", "", "", "Make the filtered shape the drawing and forget the filters. Components under a filter of the whole glyph become outlines."),
    a("Live filter", "live_list", "List live filters", "in=master", "", "Number every filter of the glyph. With `element=N` the other actions of this group add to one element instead of the whole glyph."),
    a("Metrics", "width", "Set width", "units", "600", "Set the advance width."),
    a("Metrics", "lsb", "Set left bearing", "units", "50", "Set the left side bearing; the right one is kept. In a master with an italic angle, bearings are measured along the slant."),
    a("Metrics", "rsb", "Set right bearing", "units", "50", "Set the right side bearing."),
    a("Metrics", "add_width", "Add to width", "units", "10", "Widen by this amount, half on each side."),
    a("Metrics", "center", "Centre in width", "", "", "Centre the outline in its advance width."),
    a("Metrics", "line_info", "Measure a line of text", "text", "nono", "Shape the text as the exported font would: each glyph from the left with its place, width and side bearings, and the kerning pair before it. Change them with `lsb`, `rsb`, `width` and `kern`. Uses the default master."),
    a("Metrics", "link", "Link metrics", "left|right|width formula in=master", "left =n", "Keep a side or the width at a formula: `=n`, `=n+10`, `=|n` (the opposite side of n), `=|` (the opposite side of this glyph), `=o*0.9`, `=(n+o)/2`, `=n@200` (measured at that height). It is worked out in each master and again whenever its sources change. With `in=` it counts in one master only."),
    a("Metrics", "unlink", "Unlink metrics", "left|right|width|all in=master", "all", "Forget the formulas; the numbers stay."),
    a("Metrics", "update_links", "Update links", "", "", "Work out formulas and recipes now, also those that were out of date when the file was opened."),
    a("Glyph", "decompose", "Decompose components", "", "", "Turn components into editable outlines."),
    a("Glyph", "compose", "Build accented glyph", "character", "", "Build an accented letter such as é from its base and mark. `latin1`, `latin` or `all` builds every one the font has parts for. The glyph keeps its recipe and follows its parts."),
    a("Glyph", "recipe", "Build from a recipe", "base+mark+...", "A+acutecomb", "Build the glyph from others, placed by anchors, and rebuild it whenever they change, until it is edited by hand. Its own outlines are replaced. Without a value the components it has become the recipe; `none` ends it and keeps the drawing."),
    a("Glyph", "auto_anchors", "Add top and bottom anchors", "missing", "", "Place `top` and `bottom` anchors at the centre of the outline. With `missing`, anchors that are there stay."),
    a("Glyph", "ligature_anchors", "Add ligature anchors", "missing|all|list", "missing", "Make `top_1`, `top_2` and so on for a ligature such as `f_i` from the anchors of its letter components, or of the letters its name lists. `missing` keeps the anchors that are there, `all` replaces them, `list` only says what they would be."),
    a("Glyph", "ligature_carets", "Add ligature carets", "missing|all|none", "missing", "Let the text cursor stand between the letters of a ligature such as `f_i`: anchors `caret_1`, `caret_2`, halfway between the letters, which exports write to `GDEF`. Drag them like other anchors. `none` removes them."),
    a("Glyph", "component_align", "Keep components on anchors", "on|off|list component", "off acutecomb", "A component that sits on an anchor follows it when the glyphs change. `off` leaves the component (all of them without a name, `acutecomb#2` the second) where it is and ends a recipe; `on` puts it back on the nearest anchor; `list` says which follow."),
    a("Glyph", "export_glyph", "Export glyph", "on|off", "off", "`off` leaves the glyph out of compiled fonts, such as a part that others are made of; they get its outlines. `on` puts it back. Kept in UFO and Glyphs files."),
    a("Glyph", "production_name", "Name in fonts", "name|auto", "uni0041", "The name the glyph has in compiled fonts. `auto` keeps its own name, or makes one from the code point where a font cannot hold it, so `beh-ar.init` becomes `uni0628.init`."),
    a("Glyph", "list_shapes", "List shapes", "[in=master]", "", "The shapes of a glyph, the lowest first: number, name, what it is, hidden, locked. The other shape actions take these numbers."),
    a("Glyph", "show_shape", "Show or hide a shape", "shape|all on|off [in=master]", "0 on", "A hidden shape stays in the glyph and is left out of the canvas, proofs and fonts. Like all shape actions it works in every master with the same shapes; in= says whose numbers are meant."),
    a("Glyph", "lock_shape", "Lock or unlock a shape", "shape|all on|off [in=master]", "0 on", "A locked shape shows and is exported, but its points cannot be picked or changed."),
    a("Glyph", "move_shape", "Move a shape in the list", "shape up|down|top|bottom|place [in=master]", "", "Change the order of the shapes."),
    a("Glyph", "rename_shape", "Rename a shape", "shape name [in=master]", "", "Give a shape a name."),
    a("Glyph", "duplicate_shape", "Duplicate a shape", "shape [dx dy] [in=master]", "", "A copy above the shape, moved by dx dy."),
    a("Glyph", "remove_shape", "Remove a shape", "shape [in=master]", "", "Delete a shape in every master."),
    a("Glyph", "split_shape", "Split a shape", "shape [in=master]", "", "Every outline of the shape, with the counters inside it, becomes a shape of its own."),
    a("Glyph", "join_shapes", "Join shapes", "shape shape… [in=master]", "", "Make one shape of several. Their outlines stay as they are."),
    a("Glyph", "make_shape", "Make a shape of contours", "contour… [in=master]", "", "Take contours out of their shapes into a new one."),
    a("Glyph", "add_guide", "Add guide", "font|glyph x y angle [name]", "glyph 0 500 0", "Add a guide through x y, for the whole font or for the chosen glyphs. 0 is level, 90 upright, any other angle runs counter-clockwise from level."),
    a("Glyph", "remove_guide", "Remove guides", "font|glyph name|all", "", "Remove the guides with this name, or all, of the font or of the chosen glyphs."),
    a("Glyph", "list_guides", "List guides", "", "", "The guides of the font and of the chosen glyphs in every master."),
    a("Glyph", "set_anchor", "Set anchor", "name [x y]", "top 300 700", "Add or move an anchor in every master. Without x and y it goes where it fits: over or under the middle of the drawing, along the slant of an italic, as high as glyphs of the same height have it."),
    a("Glyph", "copy_anchors", "Copy anchors", "glyph [anchors…]", "", "Take the anchors of another glyph, or only those named, in every master. They keep their height and their distance from the middle of the drawing."),
    a("Glyph", "clear_anchors", "Remove anchors", "", "", "Delete all anchors."),
    a("Glyph", "rename_anchor", "Rename anchor", "old new", "", "Rename one anchor in every master."),
    a("Glyph", "remove_anchor", "Remove one anchor", "name", "", "Delete one anchor in every master."),
    a("Glyph", "attached_marks", "List attached marks", "master", "", "For each anchor, the marks that hang from it and where, or for a mark the letters it hangs on."),
    a("Glyph", "add_component", "Add component", "glyph [x y]", "", "Add a glyph as a component, in every master: at x y, else on the anchor it fits."),
    a("Glyph", "move_component", "Move component", "component [to] x y [in=master]", "", "Move a component by x y, or with `to` put it there. `acutecomb#2` is the second acutecomb."),
    a("Glyph", "remove_component", "Remove component", "component", "", "Delete a component in every master. Marks stacked on it settle down."),
    a("Glyph", "derive", "Derive scaled copy", "new_name scale% dy", "one.sups 60 300", "Make a new glyph from this one, scaled and raised: superiors, inferiors, small caps."),
    a("Glyph", "duplicate", "Duplicate glyph", "new_name", "a.alt", "Copy this glyph under a new name."),
    a("Glyph", "new_glyph", "New glyph", "name width", "a.new 600", "Create an empty glyph."),
    a("Glyph", "add_glyphs", "Add missing glyphs", "characters|U+0E01-U+0E3A|names|latin1", "", "Add every glyph of the list that the font lacks. Accented letters are built from their parts where it has them; the rest are empty."),
    a("Glyph", "copy_glyphs", "Copy glyphs from a font", "file | glyphs…|* replace", "", "Copy glyphs from another font file, scaled to this em, each master from the one that answers to it, with the glyphs their components need. `*` takes all that this font lacks. `replace` at the end draws over glyphs that are here."),
    a("Glyph", "component_location", "Place a component on the axes", "base axis=value... [in=master]", "A wght=700", "Draw a component from another place on the axes than the glyph holding it. The axes are those of the font or those of the base glyph (`glyph_axis`), the latter also for one master with `in=`. `A#2` is the second component of A. No values removes that."),
    a("Glyph", "glyph_axis", "Set glyph axis", "name min default max", "width 0 0 100", "Give the glyph an axis of its own, or change its range. Where the glyph is used as a component, `component_location` sets the value. The masters are drawn at the default."),
    a("Glyph", "glyph_place", "Draw at a place on the glyph axes", "axis=value... [in=master]", "width=100", "Add a drawing of the glyph at this place, starting from the shape it has there. It is a layer such as `Regular @ width=100`, in every full master or in one."),
    a("Glyph", "remove_glyph_place", "Remove drawing on the glyph axes", "axis=value... [in=master]", "width=100", "Delete the drawing at this place."),
    a("Glyph", "rename_glyph_axis", "Rename glyph axis", "old new", "", "Rename an axis of the glyph, also in the components that use it."),
    a("Glyph", "remove_glyph_axis", "Remove glyph axis", "name", "", "Delete an axis of the glyph and the drawings along it."),
    a("Glyph", "vertical", "Set vertical metrics", "height origin [master]", "1000 880", "Advance height and top origin for vertical text, in every master or in one. `none` removes them."),
    a("Glyph", "rename", "Rename glyph", "new_name", "", "Rename this glyph in kerning, classes and components too. Not available when imported features use it."),
    a("Glyph", "delete_glyph", "Delete glyph", "", "", "Remove this glyph from the font."),
    a("Glyph", "unicode", "Set code points", "hex...", "0041", "Set the Unicode values, or `none`."),
    a("Glyph", "label", "Colour label", "colour", "red", "Mark the glyph in the Font Map: red, orange, yellow, green, blue, purple, grey or none. Search for `label:red` to list them."),
    a("Glyph", "tag_add", "Add tags", "tag, tag… [where search]", "needs review", "Put free words on the glyph, with commas between them. With `where` and a search such as `where script:arabic width:>600`, the glyphs found get them instead."),
    a("Glyph", "tag_remove", "Remove tags", "tag, tag…|* [where search]", "*", "Take words off the glyph; `*` takes all."),
    a("Glyph", "save_filter", "Save Font Map filter", "name = conditions", "To review = tag:\"needs review\"", "Keep a search as a filter of the Font Map. Conditions: `name:*.sc`, `script:arabic`, `tag:text`, `colour:red`, `width:>600`, `width:400..600`, `issue:any`, `filter:name`; all must hold, `not` turns one round, `or` stands between groups."),
    a("Glyph", "remove_filter", "Remove Font Map filter", "name", "", "Forget a saved filter; the glyphs stay as they are."),
    a("Glyph", "accept_proposal", "Accept the proposed outlines", "", "", "Make the proposed change. Refused when the glyph changed since it was proposed."),
    a("Glyph", "discard_proposal", "Discard the proposed outlines", "", "", "Drop the proposal and keep the glyph."),
    a("Glyph", "next_proposal", "Next waiting proposal", "", "", "Go to the next glyph with a proposal that waits, by glyph name and around the end."),
    a("Glyph", "previous_proposal", "Previous waiting proposal", "", "", "Go to the glyph before, with a proposal that waits."),
    a("Glyph", "metaball", "Add a ball", "x y radius [strength]", "300 300 120", "Balls run into each other and are traced to one outline. A strength below 0 carves."),
    a("Glyph", "metaball_change", "Change a ball", "number x y radius [strength]", "1 300 300 120", "Move or resize a ball, counted from 1, in every master."),
    a("Glyph", "metaball_remove", "Remove a ball", "number", "1", "Take a ball out, counted from 1."),
    a("Glyph", "metaball_freeze", "Keep the ball outline", "", "", "Forget the balls; the outline stays and can be edited freely."),
    a("Glyph", "import_svg", "Import vector artwork", "height|frame=height|own bottom path in=master", "700 0 artwork.svg", "Add the shapes of an SVG, PDF, Illustrator (.ai) or EPS file as editable outlines, the ink scaled to a height and standing on `bottom`. `frame=1000` scales the drawing area instead, so the icons of a set keep their sizes; `own` takes one unit of the file as one font unit. `logo.pdf#2` is the second page. Strokes become shapes, and white shapes of page files cut into what lies below. Text, pictures, gradients and whatever else is left out is named. Goes into every master unless one is given."),
    a("Glyph", "background_bdf", "Bitmap font as background", "path.bdf replace", "", "Put the bitmaps of a BDF font behind the glyphs of the same code point or name, to draw over. Glyphs that have a picture keep it unless `replace` is added. Backgrounds are never exported."),
    a("Glyph", "clear_background", "Remove background image", "", "", "Take away the picture behind the glyph."),
    a("Glyph", "clear", "Clear outlines", "", "", "Remove all outlines of the glyph."),
    a("Glyph", "snapshot_save", "Save glyph snapshot", "name in=Master", "v1", "Keep the drawing of this glyph under a name, inside the font: .gforge and all source files keep it, compiled fonts when `export_snapshots` says so. All masters, or one with in=."),
    a("Glyph", "snapshot_restore", "Restore glyph snapshot", "name in=Master", "v1", "Bring back a drawing kept with Save glyph snapshot, in all its masters or in one."),
    a("Glyph", "snapshot_list", "List glyph snapshots", "", "", "The snapshots kept in the glyph and their masters."),
    a("Glyph", "snapshot_delete", "Delete glyph snapshot", "name in=Master", "v1", "Remove a snapshot from the glyph."),
    a("Sketch", "sketch_line", "Add sketch line", "width path|x,y… in=master", "40 M 100 0 C 100 300 400 400 400 700", "Draw a pencil line on the sketch layer, which is never exported. Give a path (`M x y L x y C …`, `Z` closes it), or points `x,y` along a freehand line, which are smoothed. Width 0 is a thin guide line."),
    a("Sketch", "sketch_from_outline", "Outline to sketch", "in=master", "", "Copy the outline of the glyph to the sketch layer, to draw over it."),
    a("Sketch", "sketch_to_outline", "Sketch to outline", "in=master", "", "Add the sketch to the outlines: lines become shapes of their width with round ends, closed lines of width 0 become filled shapes. The sketch stays."),
    a("Sketch", "sketch_clear", "Clear sketch", "in=master", "", "Remove every line of the sketch layer."),
    a("Kerning", "kern", "Set kerning pair", "left right value master", "A V -60", "Set a pair of glyphs or groups; 0 removes it, or keeps a 0 that overrides a group. Without a master the value is for all masters that have none of their own."),
    a("Kerning", "kern_group", "Add to kerning group", "name glyphs", "", "Put glyphs into a group, made if there is none: `O O Oacute`. Kern it as `@O`."),
    a("Kerning", "kern_group_remove", "Take out of kerning group", "name glyphs", "", "Take glyphs out of a group."),
    a("Kerning", "kern_group_rename", "Rename kerning group", "old new", "", "Give a group another name; its pairs follow."),
    a("Kerning", "kern_group_delete", "Delete kerning group", "name", "", "Remove a group and the pairs that name it."),
    a("Kerning", "kern_scale", "Scale all kerning", "percent", "90", "Multiply every kerning value."),
    a("Kerning", "kern_prune", "Remove small pairs", "units", "3", "Delete pairs whose value is at most this large."),
    a("Kerning", "mark_features", "Build mark features", "", "", "Make the `mark` and `mkmk` features from anchors: `top` on a base takes marks with `_top`; `top_1`, `top_2` are the parts of a ligature. Letters with `entry` and `exit` get `curs`, which hangs each on the one before."),
    a("Kerning", "joining_features", "Build joining features", "", "", "Make `isol`, `fina`, `medi`, `init` and the lam-alef ligatures (`rlig`) for Arabic, Syriac, N'Ko and other joining scripts from glyph names such as `beh-ar.init`, `uni0628.medi` or `lam_alef-ar.fina`, and from Arabic presentation forms. Rules that are there already stay."),
    a("Hinting", "autohint", "Automatic hints to edit", "master", "", "Write the automatic stem hints into the glyph, so that you can change them. Hints in a glyph replace the automatic ones."),
    a("Hinting", "add_hint", "Add hint", "h|v position width|top|bottom master", "h 0 80", "Hint a horizontal (h) or vertical (v) stem, or a single top or bottom edge. Without a master it goes into all of them."),
    a("Hinting", "remove_hint", "Remove hint", "h|v position master", "h 0", "Remove the hints that have an edge at this position."),
    a("Hinting", "clear_hints", "Back to automatic hints", "master", "", "Remove the hints set by hand; the glyph is hinted automatically again."),
    a("Hinting", "zones", "Alignment zones", "master flat,overshoot...", "0,-10 500,510 700,710", "Heights that line up on screen, each with its overshoot. `auto` measures them at every export, `measure` writes the measured ones down for editing."),
    a("Hinting", "stems", "Standard stems", "master horizontal vertical", "80 90", "Usual thickness of horizontal and vertical stems, or `auto`."),
    a("Instructions", "tt_auto", "Automatic instructions to edit", "", "", "Write the automatic TrueType instructions into the font: control values, fpgm, prep and a program for every glyph. From then on they are used as they are."),
    a("Instructions", "tt_glyph", "Set glyph instructions", "instructions", "PUSH 0; MDAP[rnd]; IUP[y]", "Replace the program of a glyph. Instructions stand on lines of their own or apart by `;`, such as `PUSH 3 5` or `MIRP[rp0,min,rnd,black]`."),
    a("Instructions", "tt_program", "Set font program", "fpgm|prep instructions", "prep PUSH 511; SCANCTRL", "Replace the program with the functions (fpgm) or the one that runs at every size (prep)."),
    a("Instructions", "tt_cvt", "Set control value", "number value master", "0 700", "Change a control value, or add one with the next free number. With a master the value is only changed there."),
    a("Instructions", "tt_accept", "Keep instructions for new outline", "", "", "Use a program again after points were added or removed. Check the point numbers first."),
    a("Instructions", "tt_clear", "Remove glyph instructions", "", "", "Leave the glyph without a program."),
    a("Instructions", "tt_clear_all", "Back to automatic hinting", "", "", "Forget all TrueType instructions of the font; it is hinted automatically again."),
    a("Instructions", "tt_hints_auto", "Hint commands from automatic hints", "both", "", "Turn the automatic TrueType hints of a glyph into commands that you can change: align, link, double, between, delta. With `both` its vertical stems get commands too. Commands replace the instructions of the glyph at export."),
    a("Instructions", "tt_hint", "Add hint command", "command", "align y 0.0 zone", "Points are contour.node from 0 (`get_tt_hints` lists them) or their place such as 120,700. `align y POINT zone|grid|up|down|half|keep`; `link y FROM TO auto|stem|own|free|level` sets a distance, `stem` is the standard stem and `auto` takes it where it is near; `double y A B` rounds a stem around its middle; `between y A B POINT round|smooth`; `delta y POINT 12-14,17 +0.5 middle|final` moves a point at those sizes, before or after the rest of the outline follows. `x` works along the line. `cvt=N` names a control value. Several commands stand apart by `;`."),
    a("Instructions", "tt_set_hint", "Change hint command", "number command", "0 align y 0.0 grid", "Put another command in the place of one. Commands count from 0."),
    a("Instructions", "tt_move_hint", "Move hint command", "number to", "1 0", "Change the order. Commands that place a point always run before those that start from it."),
    a("Instructions", "tt_unhint", "Remove hint commands", "number…|all", "0", "Without any left the glyph is hinted as before."),
    a("Colour", "color_split", "Split into colour layers", "", "", "Turn every shape of the glyph into a colour layer with a glyph and a colour of its own."),
    a("Colour", "color_add", "Add colour layer", "glyph colour", "E #e5484d", "Put another glyph on top as a colour layer. A colour is #rrggbb, #rrggbbaa, the number of a palette colour, or `text`."),
    a("Colour", "color_set", "Set layer colour", "layer colour", "0 #3e63dd", "Colour one layer. Layers count from 0 at the bottom. Add /0.5 to a colour to make it half see-through."),
    a("Colour", "color_gradient", "Set layer gradient", "layer kind colours…", "0 linear #ffd60a #e5484d", "Paint one layer with a gradient: `linear`, `radial` or `sweep`, then two or more colours, each with an optional position, such as `#ffd60a@0.3`. Optional: `from=x,y` `to=x,y` `r0=` `r1=` (circles), `center=x,y` `start=` `end=` (degrees), `extend=pad`, `repeat` or `reflect`, `warp=a,b,c,d,e,f`. Without them the gradient fills the shape."),
    a("Colour", "color_place", "Place colour layer", "layer x y", "0 20 0", "Move one layer without changing its glyph. Six numbers (xx yx xy yy dx dy) also scale, turn or slant it; the layer number alone puts it back."),
    a("Colour", "color_vary", "Vary paint in a master", "layer settings… in=master", "0 to=0,900 in=Black", "Change the numbers of one layer's paint in one master only; a variable font moves between them. Settings: `from=x,y` `to=x,y` `r0=` `r1=` `center=x,y` `start=` `end=`, `warp=` and `place=` (six numbers), `stops=0,0.4,1` (every colour position), `alphas=1,0.5` (every opacity) and `opacity=` of a group. `in=` with the master comes last. Without settings the master goes back to the common paint. The kind of paint and its colours are the same in every master."),
    a("Colour", "color_group", "Fade layers together", "first last opacity%", "0 1 60", "Make neighbouring layers see-through as one picture. 100 undoes it."),
    a("Colour", "color_move", "Move colour layer", "layer to", "0 1", "Change the order of the layers."),
    a("Colour", "color_remove", "Remove colour layer", "layer", "0", "Take one layer away; its glyph stays in the font."),
    a("Colour", "color_clear", "Remove colours of the glyph", "", "", "Take all colour layers away."),
    a("Colour", "palette_color", "Set palette colour", "palette number #rrggbb", "0 0 #3e63dd", "Change a colour; the number after the last one adds it to every palette. Palettes and colours count from 0."),
    a("Colour", "palette_add", "Add palette", "", "", "Add a palette, a copy of the first one, for example for dark backgrounds."),
    a("Colour", "palette_remove", "Remove palette", "palette", "", "Delete a palette."),
    a("Colour", "palette_remove_color", "Remove palette colour", "number", "", "Delete a colour that no layer uses from every palette."),
    a("Colour", "color_blend", "Set layer blend mode", "layer mode", "0 multiply", "How a colour layer mixes with the layers below it in the glyph: normal, multiply, screen, overlay, darken, lighten, difference, hue and the other modes of COLR version 1."),
    a("Colour", "color_bitmap", "Picture of a glyph", "add ppem x y file", "", "Put a PNG, JPEG or TIFF picture on the glyph for one size in pixels: `add 128 picture.png`, with its place `add 128 0 -20 picture.png`, or `remove 128`. Exported as sbix."),
    a("Colour", "color_clear_all", "Remove all colours", "", "", "Remove every colour layer, palette and imported colour table from the font."),
    a("Variation", "axis", "Set axis", "tag min default max name", "wght 100 400 900 Weight", "Add an axis, or change its range and name."),
    a("Variation", "add_master", "Add master", "name axis=value...", "Medium wght=500", "Add a master at this location, filled with the interpolated design."),
    a("Variation", "add_partial_master", "Add master for a few glyphs", "name axis=value...", "Medium wght=500", "Add an empty master. Glyphs drawn in it (`add_layer`) use it; metrics, kerning and all other glyphs keep following the full masters."),
    a("Variation", "add_layer", "Draw glyph in a master", "glyph master", "", "Give a glyph a drawing of its own in a master that lacks it, starting from the shape it has there anyway."),
    a("Variation", "remove_layer", "Take glyph out of a master", "glyph master", "", "Delete the drawing of a glyph in one master; there it follows the other masters again."),
    a("Variation", "partial_master", "Master for a few glyphs", "on|off master", "", "On: metrics, kerning and hinting at this place come from the other masters. Off: the master counts for the whole font."),
    a("Variation", "remove_master", "Remove master", "name", "", "Delete a master and its layers from every glyph."),
    a("Variation", "rename_master", "Rename master", "old = new", "", "Give a master another name; its drawings, kerning, hints and links follow."),
    a("Variation", "remove_axis", "Remove axis", "tag", "", "Take an axis out of the font. What lies at its default stays; masters, instances and glyph swaps elsewhere on it are deleted."),
    a("Variation", "axis_map", "Set axis map", "tag user=design…|none", "wght 500=460", "Bend an axis (`avar`): at the value on the left the font looks as it would at the value on the right without the map. Ends and default stay. `none` makes it even."),
    a("Variation", "bracket", "Swap glyph along an axis", "glyph axis min max [axis min max ...] source", "dollar wght 600 900 dollar.alt", "Between min and max the glyph takes the shape of the source glyph (a bracket layer). With several axes every range must hold."),
    a("Variation", "remove_brackets", "Remove glyph swaps", "glyph", "dollar", "Delete the bracket layers of a glyph."),
    a("Variation", "add_instance", "Add named instance", "name axis=value...", "SemiBold wght=600", "Name a location for style menus and static export."),
    a("Variation", "remove_instance", "Remove named instance", "name", "", "Forget a named instance."),
    a("Variation", "stat_auto", "Style names from instances", "", "", "Forget the style names (`STAT`) that the font was opened with; exports then make them from the named instances and masters."),
    a("Variation", "export_instances", "Export static fonts", "folder", "", "Write every named instance as a hinted TTF into a folder."),
    a("Variation", "save_profile", "Save export profile", "name = formats:… instances:…|masters:… folder:… page:yes hinted:no", "Web = formats:woff2 instances:all folder:web page:yes", "Keep a named set of exports, written together. Formats: ttf otf woff woff2 pfb pfa, and variable vf-ttf vf-otf vf-woff vf-woff2. `instances:` or `masters:` take `all` or names with commas between them. `page:yes` adds an HTML page and a style sheet for the web fonts."),
    a("Variation", "remove_profile", "Remove export profile", "name", "", "Forget a named set of exports; files stay."),
    a("Variation", "export_profile", "Export a profile", "name[, folder]", "", "Write all files of an export profile. When one of them fails, none is written."),
    a("Proof", "proof_pdf", "Proof as PDF", "path.pdf size options in=master | text", "proof.pdf 36 waterfall | Hamburgefonstiv", "Write text as PDF pages with vector outlines. Options: features such as `ss01 -liga`, `lang=ar`, `script=arabic`, `waterfall` or `waterfall=12,24,48`, `page=a4` (a3, a5, letter, 400x300), `landscape`, `palette=1`. Without a text it shows a sample of the language, the script, or all scripts of the font."),
    a("Proof", "print_proof", "Print a proof", "size options in=master | text", "", "Send the pages that Proof as PDF would write to the system print command (`lp`, or `GLYPHFORGE_PRINT_COMMAND`). Prints only when this action is run."),
    a("Proof", "export_bdf", "Export BDF bitmap fonts", "sizes folder in=master", "", "Write a BDF bitmap font for each pixel size, such as `12 16 24`, from the outlines: no hinting, and no kerning, features or colours."),
    a("Proof", "install_test", "Install for testing", "all|variable in=master", "", "Build the master on the canvas (or `all` instances, or the `variable` font) as TrueType and copy it into your font folder (or `GLYPHFORGE_FONT_DIR`), in a folder of its own, `glyphforge-test`."),
    a("Proof", "uninstall_test", "Remove test fonts", "", "", "Remove the fonts that Install for testing copied."),
    a("Font info", "family", "Family name", "text", "", "The font family name."),
    a("Font info", "designer", "Designer", "text", "", "Who designed the font."),
    a("Font info", "version", "Version", "text", "1.000", "Version number, such as 1.002."),
    a("Font info", "copyright", "Copyright", "text", "", "The copyright notice."),
    a("Font info", "trademark", "Trademark", "text", "", "The trademark notice."),
    a("Font info", "manufacturer", "Manufacturer", "text", "", "Who publishes the font."),
    a("Font info", "manufacturer_url", "Maker site", "address", "", "Web address of the manufacturer."),
    a("Font info", "designer_url", "Designer site", "address", "", "Web address of the designer."),
    a("Font info", "license", "Licence", "text", "", "The licence the font comes under."),
    a("Font info", "license_url", "Licence site", "address", "", "Web address of the licence."),
    a("Font info", "description", "Description", "text", "", "A few words on the font."),
    a("Font info", "sample_text", "Sample text", "text", "", "Text that programs may show as a sample."),
    a("Font info", "vendor_id", "Vendor ID", "up to 4 letters", "", "The registered ID of the foundry. Leave empty for none."),
    a("Font info", "embedding", "Embedding", "right", "installable", "What documents may do with the font: installable, restricted, preview or editable, and also no-subsetting and bitmap-only."),
    a("Font info", "grid", "Design grid", "units parts", "100 10", "Lines every so many units, each step in this many parts (1 when left out). Points snap to the parts, and the grid button of Glyph Studio shows them. `auto` goes back to 10 units."),
    a("Font info", "ascender", "Ascender", "units master", "", "Typographic ascender of every master."),
    a("Font info", "descender", "Descender", "units master", "", "Typographic descender (negative)."),
    a("Font info", "line_gap", "Line gap", "units", "0", "Extra space between lines."),
    a("Font info", "hhea", "Apple lines", "ascender descender gap", "", "Line metrics that macOS and most browsers read (hhea). `auto` follows the ascender, descender and line gap above."),
    a("Font info", "win", "Windows lines", "ascent descent", "", "Windows cuts off what is above or below; both are positive. `auto` follows the ascender and descender."),
    a("Font info", "typo_metrics", "Typo metrics", "yes|no", "yes", "Ask Windows to space lines by the ascender, descender and line gap instead of its own two values."),
    a("Font info", "production_names", "Production names", "yes|no", "no", "`yes` renames glyphs in compiled fonts whose names a font cannot hold, and uses the names set for glyphs; `no` keeps the names of the project."),
    a("Font info", "export_overlaps", "Overlaps in static fonts", "remove|keep", "keep", "`remove`, the usual setting, merges shapes that run into one another in static fonts; the drawing keeps them. Variable fonts always keep them and mark them as overlapping. Glyphs with instructions of their own stay as drawn."),
    a("Font info", "export_directions", "Contour directions in fonts", "fix|keep", "keep", "`fix`, the usual setting, turns outlines around in compiled fonts where needed, so that outer contours run clockwise in TrueType and counter-clockwise in PostScript outlines. What is filled does not change."),
    a("Font info", "export_snapshots", "Snapshots in fonts", "yes|no", "yes", "`yes` puts the snapshots of the glyphs into compiled fonts too, for opening them here again; anyone who has the font could read those older drawings. `no`, the usual setting, leaves them out. .gforge and source files always keep them."),
    a("Font info", "cap_height", "Cap height", "units master", "", "Height of capital letters."),
    a("Font info", "x_height", "x-height", "units master", "", "Height of lowercase letters."),
    a("Font info", "italic_angle", "Italic angle", "degrees master", "0", "Negative for a right-leaning italic. Side bearings are then measured along the slant, at half the x-height."),
    a("Font info", "underline", "Underline", "position thickness", "-100 50", "Underline position and thickness."),
    a("Font info", "vertical_line", "Vertical line metrics", "ascender descender line_gap", "500 -500 0", "Room to the right and left of the middle of a vertical line (`vhea`), and the gap between lines. `auto` is half the em to each side."),
    a("Font info", "upm", "Units per em", "units", "1000", "Change the em size and scale the whole font to match."),
];

pub fn find(id: &str) -> Option<&'static Action> {
    ACTIONS.iter().find(|a| a.id == id)
}

/// `true` when the action works on the font, not on the chosen glyphs.
pub fn is_font_wide(a: &Action) -> bool {
    matches!(a.group, "Font info" | "Kerning" | "Variation" | "Proof") || matches!(a.id, "compose" | "new_glyph" | "add_glyphs" | "copy_glyphs" | "save_filter" | "remove_filter" | "save_profile" | "remove_profile" | "export_profile" | "zones" | "stems" | "color_clear_all" | "tt_program" | "tt_cvt" | "tt_clear_all") || a.id.starts_with("palette_")
}

/// The glyph to go on with after an action on `glyph`: another one for the proposal steps.
pub fn goes_to(p: &FontProject, id: &str, glyph: &str) -> Option<String> {
    let forward = match id {
        "next_proposal" => true,
        "previous_proposal" => false,
        _ => return None,
    };
    p.step_proposal(glyph, forward).map(|s| s.0.to_string())
}

/// Every action as a Markdown page (`docs/actions.md`).
pub fn markdown() -> String {
    let mut s = String::from("# Actions\n\nThis page is generated: `glyphforge-codemode --actions > docs/actions.md`.\n\nEach action works in three places: the **Actions** page of the app, `action(\"id\", \"values\")` in Code Mode, and the MCP tool. `action_all` runs glyph actions on every glyph. Values are typed with spaces between them.\n");
    let mut group = "";
    for a in ACTIONS {
        if a.group != group {
            group = a.group;
            s.push_str(&format!("\n## {}\n\n| Action | Id | Values | Example | What it does |\n|---|---|---|---|---|\n", group));
        }
        let code = |t: &str| if t.is_empty() { String::new() } else { format!("`{}`", t.replace('|', "\\|")) };
        s.push_str(&format!("| {} | `{}` | {} | {} | {} |\n", a.title, a.id, code(a.params), code(a.default), a.help.replace('|', "\\|")));
    }
    s
}

/// `true` when the action makes sense for one glyph only.
pub fn single_glyph(a: &Action) -> bool {
    matches!(a.id, "derive" | "duplicate" | "import_svg" | "rename" | "unicode" | "vertical" | "next_proposal" | "previous_proposal" | "component_location" | "glyph_axis" | "rename_glyph_axis" | "remove_glyph_axis" | "glyph_place" | "remove_glyph_place" | "tt_glyph" | "metaball" | "metaball_change" | "metaball_remove" | "metaball_freeze")
}

fn num(v: f32) -> String {
    let s = format!("{:.2}", v);
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// The present value of a font setting, for showing next to the entry field.
pub fn current_value(p: &FontProject, id: &str) -> Option<String> {
    let m = &p.masters.first()?.metrics;
    if let Some(f) = crate::font_info::field(id) {
        return Some(p.info.names.get(&f.name_id).cloned().unwrap_or_default());
    }
    Some(match id {
        "vendor_id" => p.info.vendor_id.clone(),
        "embedding" => crate::font_info::rights_text(p.info.fs_type.unwrap_or(0)),
        "grid" => p.info.grid.map_or("auto".into(), |g| g.text()),
        "export_overlaps" => if p.info.keep_overlaps { "keep" } else { "remove" }.into(),
        "export_directions" => if p.info.keep_direction { "keep" } else { "fix" }.into(),
        "export_snapshots" => if p.info.keep_snapshots { "yes" } else { "no" }.into(),
        "production_names" => if p.info.keep_names { "no" } else { "yes" }.into(),
        "typo_metrics" => if p.info.typo_metrics == Some(false) { "no" } else { "yes" }.into(),
        "hhea" if m.hhea_ascender.or(m.hhea_descender).or(m.hhea_line_gap).is_some() => {
            let (a, d, g) = m.hhea_values();
            format!("{} {} {}", num(a), num(d), num(g))
        }
        "win" if m.win_ascent.or(m.win_descent).is_some() => format!("{} {}", num(m.win_values().0), num(m.win_values().1)),
        "hhea" | "win" => "auto".into(),
        "family" => p.family_name.clone(),
        "designer" => p.designer.clone(),
        "version" => p.version.clone(),
        "ascender" => num(m.typo_ascender),
        "descender" => num(m.typo_descender),
        "line_gap" => num(m.typo_line_gap),
        "cap_height" => num(m.cap_height),
        "x_height" => num(m.x_height),
        "italic_angle" => num(m.italic_angle),
        "underline" => p.underline.map(|(a, b)| format!("{} {}", num(a), num(b))).unwrap_or_else(|| "automatic".into()),
        "vertical_line" => p.vhea.map(|(a, b, c)| [a, b, c].map(num).join(" ")).unwrap_or_else(|| "automatic".into()),
        "upm" => num(m.upm),
        "zones" | "stems" => {
            let s = p.hinting.get(&p.masters.first()?.name).cloned().unwrap_or_default();
            match id {
                "zones" if !s.zones.is_empty() => s.zones_text(),
                "stems" if (s.std_h, s.std_v) != (0, 0) => format!("{} {}", s.std_h, s.std_v),
                _ => "automatic".into(),
            }
        }
        "kern_scale" | "kern_prune" => format!("{} pairs", p.kerning_pairs.len()),
        _ => return None,
    })
}

/// Apply `x' = a x + c y + e`, `y' = b x + d y + f` to a layer's outlines, components and anchors.
pub(crate) fn transform(layer: &mut GlyphLayer, m: [f32; 6]) {
    let f = |p: Pt| Pt::new(m[0] * p.x + m[2] * p.y + m[4], m[1] * p.x + m[3] * p.y + m[5]);
    for e in &mut layer.elements {
        for n in e.contours.iter_mut().flat_map(|c| c.nodes.iter_mut()) {
            n.pt = f(n.pt);
        }
        if e.component_ref.is_some() {
            e.offset = f(e.offset);
            e.scale = Pt::new(e.scale.x * m[0], e.scale.y * m[3]);
        }
    }
    for a in &mut layer.anchors {
        a.pt = f(a.pt);
    }
    let size = (m[0] * m[3] - m[1] * m[2]).abs().sqrt();
    for s in &mut layer.sketch {
        s.width *= size;
        s.line.nodes.iter_mut().for_each(|n| n.pt = f(n.pt));
    }
    // Hints stay as long as their edges keep level.
    layer.hints.retain(|h| (if h.is_vertical { m[2] } else { m[1] }).abs() < 1e-6);
    for h in &mut layer.hints {
        let (k, d) = if h.is_vertical { (m[0], m[4]) } else { (m[3], m[5]) };
        h.transform(k, d);
    }
}

fn each_contour(layer: &mut GlyphLayer, mut f: impl FnMut(&mut Contour) -> bool) -> bool {
    let mut changed = false;
    for c in layer.elements.iter_mut().filter(|e| !e.locked).flat_map(|e| e.contours.iter_mut()) {
        changed |= f(c);
    }
    changed
}

fn replace_contour(slot: &mut Contour, new: Option<Contour>) -> bool {
    match new {
        Some(c) => {
            *slot = c;
            true
        }
        None => false,
    }
}

/// Split a layer into the shapes below and the top shape: elements first, else contours.
fn split_top(layer: &GlyphLayer) -> Option<(Vec<Contour>, Vec<Contour>)> {
    let filled: Vec<&Element> = layer.elements.iter().filter(|e| !e.contours.is_empty()).collect();
    match filled.as_slice() {
        [] => None,
        [one] if one.contours.len() < 2 => None,
        [one] => {
            let (rest, top) = one.contours.split_at(one.contours.len() - 1);
            Some((rest.to_vec(), top.to_vec()))
        }
        [rest @ .., top] => Some((rest.iter().flat_map(|e| e.contours.iter().cloned()).collect(), top.contours.clone())),
    }
}

fn set_outline(layer: &mut GlyphLayer, contours: Vec<Contour>) {
    layer.elements.retain(|e| e.contours.is_empty() && e.component_ref.is_some());
    layer.elements.insert(0, Element::outline("Outline", contours));
}

/// Values typed for an action.
struct Args<'a> {
    text: &'a str,
    words: Vec<&'a str>,
}

impl Args<'_> {
    fn n(&self, i: usize) -> Result<f32, String> {
        let w = self.words.get(i).ok_or_else(|| "a value is missing".to_string())?;
        w.trim_end_matches('%').parse::<f32>().ok().filter(|v| v.is_finite() && v.abs() < 1e6).ok_or_else(|| format!("`{}` is not a number", w))
    }
    /// Second value, or the first one again when only one was given.
    fn n2(&self) -> Result<(f32, f32), String> {
        let x = self.n(0)?;
        Ok((x, if self.words.len() > 1 { self.n(1)? } else { x }))
    }
    fn word(&self, i: usize) -> Result<&str, String> {
        self.words.get(i).copied().ok_or_else(|| "a value is missing".to_string())
    }
}

/// The highest part number among the ligature anchors of a glyph.
fn ligature_parts(g: &Glyph, master: &str, classes: &std::collections::BTreeSet<String>) -> usize {
    let anchors = g.layers.get(master).into_iter().flat_map(|l| &l.anchors);
    let numbers = anchors.filter_map(|a| a.name.rsplit_once('_').filter(|a| classes.contains(a.0))?.1.parse::<usize>().ok());
    // No ligature has more.
    numbers.filter(|k| *k <= 64).max().unwrap_or(0)
}

/// Edit one layer. `Ok(true)` when it changed.
fn edit_layer(id: &str, layer: &mut GlyphLayer, args: &Args) -> Result<bool, String> {
    let Some(b) = layer.bounds() else {
        // Empty glyphs and glyphs of components still have a width and anchors.
        return Ok(match id {
            "set_anchor" => {
                put_anchor(layer, args.word(0)?, Pt::new(args.n(1)?, args.n(2)?));
                true
            }
            "clear_anchors" => !std::mem::take(&mut layer.anchors).is_empty(),
            "width" => {
                layer.advance_width = args.n(0)?;
                true
            }
            "scale" => {
                layer.advance_width *= args.n(0)? / 100.0;
                true
            }
            _ => false,
        });
    };
    let (cx, cy) = ((b.0 + b.2) * 0.5, (b.1 + b.3) * 0.5);
    let flipped = |layer: &mut GlyphLayer| each_contour(layer, |c| {
        ops::reverse(c);
        true
    });
    Ok(match id {
        "move" => {
            transform(layer, [1.0, 0.0, 0.0, 1.0, args.n(0)?, args.n(1)?]);
            true
        }
        "scale" => {
            let (x, y) = args.n2()?;
            if x <= 0.0 || y <= 0.0 {
                return Err("scale needs percentages above 0".into());
            }
            transform(layer, [x / 100.0, 0.0, 0.0, y / 100.0, 0.0, 0.0]);
            layer.advance_width *= x / 100.0;
            true
        }
        "rotate" => {
            let (s, c) = args.n(0)?.to_radians().sin_cos();
            transform(layer, [c, s, -s, c, cx - c * cx + s * cy, cy - s * cx - c * cy]);
            true
        }
        "slant" => {
            let d = args.n(0)?;
            if d.abs() > 80.0 {
                return Err("slant needs an angle between -80 and 80".into());
            }
            transform(layer, [1.0, 0.0, d.to_radians().tan(), 1.0, 0.0, 0.0]);
            true
        }
        "flip_h" => {
            transform(layer, [-1.0, 0.0, 0.0, 1.0, 2.0 * cx, 0.0]);
            flipped(layer)
        }
        "flip_v" => {
            transform(layer, [1.0, 0.0, 0.0, -1.0, 0.0, 2.0 * cy]);
            flipped(layer)
        }
        "fit_height" => {
            let (lo, hi) = (args.n(0)?, args.n(1)?);
            if hi <= lo || b.3 - b.1 < 0.01 {
                return Err("top must be above bottom".into());
            }
            let k = (hi - lo) / (b.3 - b.1);
            transform(layer, [1.0, 0.0, 0.0, k, 0.0, lo - b.1 * k]);
            true
        }
        "union" => crate::boolean::remove_overlap(layer),
        "subtract" | "intersect" | "exclude" => {
            let Some((rest, top)) = split_top(layer) else { return Err("needs at least two shapes in the glyph".into()) };
            let op = match id {
                "subtract" => BoolOp::Subtract,
                "intersect" => BoolOp::Intersect,
                _ => BoolOp::Exclude,
            };
            set_outline(layer, boolean_contours(&rest, &top, op));
            true
        }
        "extremes" => each_contour(layer, |c| {
            let n = ops::add_extremes(c);
            replace_contour(c, n)
        }),
        "simplify" => {
            let tol = args.n(0)?.max(0.0) as f64;
            each_contour(layer, |c| {
                let n = ops::simplify(c, tol);
                replace_contour(c, n)
            })
        }
        "to_cubic" => each_contour(layer, |c| {
            let n = ops::to_cubic(c);
            replace_contour(c, n)
        }),
        "balance" => each_contour(layer, ops::balance),
        "harmonize" => each_contour(layer, ops::harmonize),
        "round" => {
            let g = args.n(0)?;
            if g <= 0.0 {
                return Err("the grid must be above 0".into());
            }
            each_contour(layer, |c| ops::round_to(c, g))
        }
        "reverse" => flipped(layer),
        "direction_tt" | "direction_ps" => {
            let mut all: Vec<Contour> = layer.elements.iter().flat_map(|e| e.contours.iter().cloned()).collect();
            let changed = ops::correct_direction(&mut all, id == "direction_tt");
            let mut it = all.into_iter();
            for c in layer.elements.iter_mut().flat_map(|e| e.contours.iter_mut()) {
                if let Some(n) = it.next() {
                    *c = n;
                }
            }
            changed
        }
        "start_node" => each_contour(layer, ops::normalize_start),
        "close" => each_contour(layer, |c| {
            let open = !c.closed && c.nodes.len() > 2;
            c.closed |= open;
            open
        }),
        "remove_small" => {
            let min = args.n(0)?;
            let mut hit = false;
            for e in &mut layer.elements {
                let n = e.contours.len();
                e.contours.retain(|c| crate::geometry::signed_area(c).abs() >= min);
                hit |= n != e.contours.len();
            }
            hit
        }
        "bold" | "offset" | "inline" => {
            let (dx, dy) = args.n2()?;
            let src: Vec<Contour> = layer.elements.iter().flat_map(|e| e.contours.iter().cloned()).collect();
            let refs: Vec<&Contour> = src.iter().collect();
            if id == "inline" {
                let mut inner: Vec<Contour> = src.iter().map(|c| ops::offset(c, &refs, -dx, -dx)).collect();
                inner.iter_mut().for_each(ops::reverse);
                let mut all = src.clone();
                all.append(&mut inner);
                set_outline(layer, all);
            } else {
                each_contour(layer, |c| {
                    *c = ops::offset(c, &refs, dx, dy);
                    true
                });
                if id == "bold" {
                    transform(layer, [1.0, 0.0, 0.0, 1.0, dx, 0.0]);
                    layer.advance_width += 2.0 * dx;
                }
            }
            true
        }
        "shadow" => {
            let (dx, dy) = (args.n(0)?, args.n(1)?);
            let src: Vec<Contour> = layer.elements.iter().flat_map(|e| e.contours.iter().cloned()).collect();
            set_outline(layer, crate::effects::shadow(src, dx, dy));
            true
        }
        "round_corners" => {
            let r = args.n(0)?;
            each_contour(layer, |c| {
                *c = crate::geometry::apply_smart_corners(c, r, 0.0);
                true
            })
        }
        "ink_traps" => {
            let (d, w) = args.n2()?;
            each_contour(layer, |c| {
                *c = crate::geometry::apply_ink_traps(c, d, w, 105.0);
                true
            })
        }
        "width" => {
            layer.advance_width = args.n(0)?;
            true
        }
        "add_width" => {
            let d = args.n(0)?;
            transform(layer, [1.0, 0.0, 0.0, 1.0, d * 0.5, 0.0]);
            layer.advance_width += d;
            true
        }
        "auto_anchors" => {
            for (name, y) in [("top", b.3), ("bottom", b.1.min(0.0))] {
                if args.words.first() != Some(&"missing") || !layer.anchors.iter().any(|a| a.name == name) {
                    put_anchor(layer, name, Pt::new(cx.round(), y));
                }
            }
            true
        }
        "set_anchor" => {
            let p = Pt::new(args.n(1)?, args.n(2)?);
            put_anchor(layer, args.word(0)?, p);
            true
        }
        "clear_anchors" => {
            let had = !layer.anchors.is_empty();
            layer.anchors.clear();
            had
        }
        "clear" => {
            layer.elements.clear();
            true
        }
        _ => return Err(format!("unknown action `{}`", id)),
    })
}

fn put_anchor(layer: &mut GlyphLayer, name: &str, pt: Pt) {
    match layer.anchors.iter_mut().find(|a| a.name == name) {
        Some(a) => a.pt = pt,
        None => layer.anchors.push(Anchor { name: name.to_string(), pt }),
    }
}

fn valid_name(p: &FontProject, name: &str) -> Result<(), String> {
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)) {
        return Err(format!("`{}` is not a valid glyph name (letters, digits, `.`, `_`, `-`)", name));
    }
    if p.glyphs.contains_key(name) {
        return Err(format!("the font already has a glyph named `{}`", name));
    }
    Ok(())
}

/// Add a glyph and keep the stored glyph order complete.
pub(crate) fn add_glyph(p: &mut FontProject, g: Glyph) {
    if !p.glyph_order.is_empty() && !p.glyph_order.contains(&g.name) {
        p.glyph_order.push(g.name.clone());
    }
    p.glyphs.insert(g.name.clone(), g);
}

const SPACING_MARKS: &[(u32, u32)] = &[
    (0x300, 0x60), (0x301, 0xB4), (0x302, 0x2C6), (0x303, 0x2DC), (0x304, 0xAF), (0x306, 0x2D8), (0x307, 0x2D9), (0x308, 0xA8),
    (0x30A, 0x2DA), (0x30B, 0x2DD), (0x30C, 0x2C7), (0x327, 0xB8), (0x328, 0x2DB),
];

/// Canonical decompositions (`target base mark...`, hexadecimal) of Latin, Greek and Cyrillic.
fn decompositions() -> impl Iterator<Item = Vec<u32>> {
    include_str!("compose_table.txt").lines().map(|l| l.split(' ').filter_map(|h| u32::from_str_radix(h, 16).ok()).collect())
}

fn below(mark: u32) -> bool {
    matches!(mark, 0x323..=0x333 | 0x339..=0x33C | 0x345 | 0x347..=0x349)
}

/// The combining code point a mark glyph stands for, also when the font only has the spacing
/// form of it, or a variant such as `acutecomb.case`.
fn mark_code(p: &FontProject, name: &str) -> u32 {
    let own = p.glyphs.get(name).and_then(|g| g.unicode);
    let cp = own.or_else(|| crate::glyph_db::unicode_for_name(name.split('.').next()?)).unwrap_or(0);
    SPACING_MARKS.iter().find(|s| s.1 == cp).map_or(cp, |s| s.0)
}

/// A base with marks on it, as components, in one master. Marks attach through anchors when both
/// glyphs have them (`top` and `_top`), otherwise they are centred above or below the base.
pub(crate) fn assemble(p: &FontProject, base: &str, marks: &[&str], master: &str) -> Option<GlyphLayer> {
    let x_height = p.masters.iter().find(|m| m.name == master)?.metrics.x_height;
    let code = |n: &str| p.glyphs.get(n).and_then(|g| g.unicode).unwrap_or(0);
    // d, l, L and t take an apostrophe-like caron at the right.
    let side_caron = matches!((code(base), marks), (0x64 | 0x6C | 0x4C | 0x74, [m]) if matches!(code(m), 0x315 | 0x2019 | 0x2BC));
    let shape = |n: &str| -> Option<(GlyphLayer, (f32, f32, f32, f32))> {
        let l = p.glyphs.get(n)?.layers.get(master)?;
        let flat = crate::ttf_compiler::flatten_layer_components(p, l, master);
        let b = flat.bounds()?;
        Some((flat, b))
    };
    let (bl, bb) = shape(base)?;
    let mut anchors = bl.anchors.clone();
    let mut layer = GlyphLayer::new(master, bl.advance_width, vec![Element::component(base, base, Pt::new(0.0, 0.0))]);
    let (mut top, mut bottom) = (bb.3, bb.1);
    let gap = (x_height * 0.12).max(1.0);
    let hangs = |mark: &str, ink_top: f32| match mark_code(p, mark) {
        0 => ink_top <= 0.0,
        cp => below(cp),
    };
    for &mark in marks {
        let Some((ml, mb)) = shape(mark) else { continue };
        let hook = if side_caron { None } else { ml.anchors.iter().find_map(|m| {
            let n = m.name.strip_prefix('_')?;
            Some((m.pt, anchors.iter().find(|a| a.name == n)?.pt, n.to_string()))
        }) };
        let off = match &hook {
            Some((m, b, _)) => b.sub(*m),
            None if side_caron => Pt::new(bb.2 + gap * 0.5 - mb.0, bb.3 - mb.3),
            None => {
                let x = (bb.0 + bb.2) * 0.5 - (mb.0 + mb.2) * 0.5;
                let y = if hangs(mark, mb.3) {
                    if bottom < -gap { bottom - gap - mb.3 } else { 0.0 }
                } else if top > x_height * 1.05 || top > bb.3 {
                    // Capitals and stacked marks: keep the distance the mark has over x-height.
                    let own = mb.1 - x_height;
                    top + if own > 0.0 && own < x_height * 0.5 { own } else { gap } - mb.1
                } else {
                    0.0
                };
                Pt::new(x, y)
            }
        };
        // The next mark stacks on this one.
        if let Some((_, _, n)) = &hook {
            if let Some(next) = ml.anchors.iter().find(|a| a.name == *n) {
                let q = next.pt.add(off);
                if let Some(a) = anchors.iter_mut().find(|a| a.name == *n) {
                    a.pt = q;
                }
            }
        }
        top = top.max(mb.3 + off.y);
        bottom = bottom.min(mb.1 + off.y);
        layer.elements.push(Element::component(mark, mark, Pt::new(off.x.round(), off.y.round())));
    }
    layer.anchors = anchors.into_iter().filter(|a| !a.name.starts_with('_')).collect();
    Some(layer)
}

/// Build an accented glyph from components; it keeps the recipe and follows its parts.
fn compose_one(p: &mut FontProject, d: &[u32], cmap: &BTreeMap<u32, String>) -> Result<String, String> {
    let (target, base_cp, marks) = (d[0], d[1], &d[2..]);
    let above = marks.iter().any(|&m| !below(m) && m != 0x328);
    let dotless = match base_cp {
        0x69 if above => cmap.get(&0x131),
        0x6A if above => cmap.get(&0x237),
        _ => None,
    };
    let base = dotless.or_else(|| cmap.get(&base_cp)).ok_or_else(|| format!("no base glyph U+{:04X}", base_cp))?.clone();
    let mut parts = Vec::new();
    // d, l, L and t take an apostrophe-like caron at the right; g takes its cedilla on top.
    let side_caron = marks == [0x30C] && matches!(base_cp, 0x64 | 0x6C | 0x4C | 0x74);
    let apostrophe = [0x315, 0x2019, 0x2BC].iter().find_map(|c| cmap.get(c));
    for &m in marks {
        if m == 0x31B && !p.glyphs[&base].layers.values().any(|l| l.anchors.iter().any(|a| a.name == "horn")) {
            return Err(format!("`{}` needs a `horn` anchor for this letter", base));
        }
        if side_caron {
            parts.push(apostrophe.ok_or("no apostrophe glyph for the side caron")?.clone());
            continue;
        }
        if (base_cp, m) == (0x67, 0x327) {
            let turned = [0x312, 0x2018].iter().find_map(|c| cmap.get(c));
            parts.push(turned.ok_or("no turned comma glyph for this letter")?.clone());
            continue;
        }
        let alt = SPACING_MARKS.iter().find(|s| s.0 == m).map(|s| s.1);
        let name = cmap.get(&m).or_else(|| alt.and_then(|a| cmap.get(&a))).ok_or_else(|| format!("no mark glyph U+{:04X}", m))?;
        parts.push(name.clone());
    }
    let name = crate::glyph_db::canonical_name_for_unicode(target);
    let mut g = Glyph::new(name.clone(), Some(target));
    let masters: Vec<String> = p.masters.iter().map(|m| m.name.clone()).collect();
    let marks: Vec<&str> = parts.iter().map(String::as_str).collect();
    for master in masters {
        if let Some(l) = assemble(p, &base, &marks, &master) {
            g.layers.insert(master, l);
        }
    }
    g.links.recipe = Some([&[base.as_str()], &marks[..]].concat().join("+"));
    if g.layers.is_empty() {
        return Err(format!("{} has no outline to build from", base));
    }
    add_glyph(p, g);
    Ok(name)
}

pub(crate) fn compose(p: &mut FontProject, what: &str) -> Result<String, String> {
    let mut cmap: BTreeMap<u32, String> = BTreeMap::new();
    for (n, g) in &p.glyphs {
        for u in g.all_unicodes() {
            cmap.entry(u).or_insert_with(|| n.clone());
        }
    }
    let range = match what {
        "latin1" => Some(0xC0..=0xFF),
        "latin" => Some(0xC0..=0x24F),
        "all" => Some(0..=0x10FFFF),
        _ => None,
    };
    if let Some(range) = range {
        let (mut made, mut missing) = (0, 0);
        for d in decompositions().filter(|d| range.contains(&d[0]) && !cmap.contains_key(&d[0])) {
            match compose_one(p, &d, &cmap) {
                Ok(_) => made += 1,
                Err(_) => missing += 1,
            }
        }
        return Ok(format!("Built {} accented glyphs; {} lack a base or mark", made, missing));
    }
    let mut ch = what.chars();
    let cp = match (ch.next(), ch.next()) {
        (Some(c), None) => c as u32,
        _ => u32::from_str_radix(what.trim_start_matches("U+").trim_start_matches("u+"), 16).map_err(|_| "type one character, a code such as 00E9, or latin1, latin, all".to_string())?,
    };
    let d = decompositions().find(|d| d[0] == cp).ok_or_else(|| format!("U+{:04X} is not an accented letter", cp))?;
    if let Some(n) = cmap.get(&cp) {
        return Err(format!("the font already has U+{:04X} as `{}`", cp, n));
    }
    compose_one(p, &d, &cmap).map(|n| format!("Built {}", n))
}

/// Mark-to-base, mark-to-ligature and mark-to-mark positioning from the anchors of every master.
fn mark_features(p: &mut FontProject) -> Result<String, String> {
    use crate::gpos::{Anchor as At, MarkRec, PosLookup, PosSubtable};
    let default = p.default_master_name();
    let classes: std::collections::BTreeSet<String> = p
        .glyphs
        .values()
        .filter_map(|g| g.layers.get(&default))
        .flat_map(|l| l.anchors.iter().filter_map(|a| a.name.strip_prefix('_')).filter(|n| !n.is_empty()).map(String::from))
        .collect();
    let joins = p.glyphs.values().filter_map(|g| g.layers.get(&default)).any(|l| l.anchors.iter().any(|a| a.name == "entry" || a.name == "exit"));
    if classes.is_empty() && !joins {
        return Err("no mark has an anchor such as `_top`, and no letter `entry` or `exit`: add `_top` to marks and `top` to bases first".into());
    }
    let dirs = crate::kern_groups::Directions::new(p);
    // Every master gives the same lookups with its own numbers.
    let build = |master: &str| -> Vec<(&'static str, PosLookup)> {
        let find = |g: &Glyph, name: &str| -> At {
            let l = g.layers.get(master).filter(|l| l.anchors.iter().any(|a| a.name == name)).or_else(|| g.layers.get(&default))?;
            l.anchors.iter().find(|a| a.name == name).map(|a| (a.pt.x.round() as i16, a.pt.y.round() as i16))
        };
        let mut out = Vec::new();
        for c in &classes {
            let marks: Vec<MarkRec> = p.glyphs.iter().filter_map(|(n, g)| Some((n.clone(), 0, find(g, &format!("_{}", c))?))).collect();
            let is_mark = |g: &Glyph| g.layers.get(&default).is_some_and(|l| l.anchors.iter().any(|a| a.name.starts_with('_')));
            let on = |wanted: bool| -> Vec<(String, Vec<At>)> {
                p.glyphs.iter().filter(|(_, g)| is_mark(g) == wanted).filter_map(|(n, g)| Some((n.clone(), vec![Some(find(g, c)?)]))).collect()
            };
            let ligs: Vec<(String, Vec<Vec<At>>)> = p
                .glyphs
                .iter()
                .filter_map(|(n, g)| {
                    // As many parts as any anchor numbers; a part without this one stays empty.
                    let count = ligature_parts(g, &default, &classes);
                    let parts: Vec<Vec<At>> = (1..=count).map(|i| vec![find(g, &format!("{}_{}", c, i))]).collect();
                    parts.iter().any(|p| p[0].is_some()).then(|| (n.clone(), parts))
                })
                .collect();
            let (bases, stacked) = (on(false), on(true));
            let lookup = |kind, st| PosLookup { kind, flag: 0, mark_set: None, kern: false, subtables: vec![st] };
            if !bases.is_empty() {
                out.push(("mark", lookup(4, PosSubtable::MarkBase { marks: marks.clone(), bases })));
            }
            if !ligs.is_empty() {
                out.push(("mark", lookup(5, PosSubtable::MarkLig { marks: marks.clone(), ligs })));
            }
            if !stacked.is_empty() {
                out.push(("mkmk", lookup(6, PosSubtable::MarkMark { marks, bases: stacked })));
            }
        }
        // Letters that hang on one another. Right to left the last one keeps its height, as fonts
        // of those scripts expect; marks between them do not count.
        for rtl in [false, true] {
            let all = p.glyphs.iter().filter(|(n, _)| (dirs.glyph(n) == Some(true)) == rtl);
            let joined: Vec<(String, At, At)> = all.map(|(n, g)| (n.clone(), find(g, "entry"), find(g, "exit"))).filter(|j| j.1.is_some() || j.2.is_some()).collect();
            if !joined.is_empty() {
                out.push(("curs", PosLookup { kind: 3, flag: 8 | u16::from(rtl), mark_set: None, kern: false, subtables: vec![PosSubtable::Cursive(joined)] }));
            }
        }
        out
    };
    let made = build(&default);
    if made.is_empty() {
        return Err("no base glyph has an anchor for the marks".into());
    }
    let others: Vec<(String, Vec<(&str, PosLookup)>)> = p.masters.iter().filter(|m| m.name != default).map(|m| (m.name.clone(), build(&m.name))).collect();
    let marks: Vec<String> = p.glyphs.iter().filter(|(_, g)| g.layers.get(&default).is_some_and(|l| l.anchors.iter().any(|a| a.name.starts_with('_')))).map(|(n, _)| n.clone()).collect();

    if p.layout.is_empty() {
        crate::fea::adopt(p);
    }
    let l = &mut p.layout;
    // Lookups only the old mark features used go silent; their numbers stay valid for the rest.
    let is_ours = |t: &str| matches!(t, "mark" | "mkmk") && !classes.is_empty() || t == "curs" && joins;
    let kept: std::collections::BTreeSet<u16> = l.pos_features.iter().filter(|f| !is_ours(&f.0)).flat_map(|f| f.1.clone()).collect();
    for i in l.pos_features.iter().filter(|f| is_ours(&f.0)).flat_map(|f| f.1.clone()).filter(|i| !kept.contains(i)) {
        if let Some(old) = l.pos_lookups.get_mut(i as usize) {
            old.subtables.clear();
        }
        l.pos_masters.values_mut().for_each(|m| {
            m.remove(&(i as usize));
        });
    }
    let first = l.pos_lookups.len();
    for tag in ["mark", "mkmk", "curs"].into_iter().filter(|t| is_ours(t)) {
        let ids: Vec<u16> = made.iter().enumerate().filter(|(_, m)| m.0 == tag).map(|(i, _)| (first + i) as u16).collect();
        if l.pos_features.iter().any(|f| f.0 == tag) {
            l.pos_features.iter_mut().filter(|f| f.0 == tag).for_each(|f| f.1 = ids.clone());
        } else if !ids.is_empty() {
            l.pos_features.push((tag.into(), ids));
            let fi = l.pos_features.len() as u16 - 1;
            if l.pos_langsys.is_empty() {
                let mut scripts = vec![crate::gsub::LangSys { script: "DFLT".into(), lang: "dflt".into(), ..Default::default() }];
                scripts.extend(l.langsys.iter().filter(|s| s.script != "DFLT").map(|s| crate::gsub::LangSys { required: None, features: Vec::new(), ..s.clone() }));
                l.pos_langsys = scripts;
            }
            l.pos_langsys.iter_mut().for_each(|s| s.features.push(fi));
        }
    }
    for (m, lookups) in others {
        for (i, (_, other)) in lookups.into_iter().enumerate() {
            if made.get(i).is_some_and(|d| d.1 != other) {
                l.pos_masters.entry(m.clone()).or_default().insert(first + i, other);
            }
        }
    }
    l.pos_lookups.extend(made.into_iter().map(|m| m.1));
    for m in &marks {
        l.glyph_class.insert(m.clone(), 3);
    }
    let hung = l.pos_lookups[first..].iter().flat_map(|l| &l.subtables).map(|s| if let PosSubtable::Cursive(j) = s { j.len() } else { 0 }).sum::<usize>();
    let of_marks = l.pos_lookups[first..].iter().filter(|l| l.kind != 3).count();
    let hung = if hung > 0 { format!("; {hung} letters joined at entry and exit") } else { String::new() };
    Ok(format!("{of_marks} mark lookups for {} marks{hung}", marks.len()))
}

/// Label colours by name.
pub const LABELS: [(&str, [u8; 4]); 7] = [
    ("red", [239, 68, 68, 255]),
    ("orange", [249, 115, 22, 255]),
    ("yellow", [234, 179, 8, 255]),
    ("green", [34, 197, 94, 255]),
    ("blue", [59, 130, 246, 255]),
    ("purple", [168, 85, 247, 255]),
    ("grey", [148, 163, 184, 255]),
];

/// Put an image behind a glyph, its ink fitted between `bottom` and `top` like a traced one.
pub fn set_background(p: &mut FontProject, glyph: &str, image: &[u8], bottom: f32, top: f32) -> Result<String, String> {
    let b = crate::trace::read_image(image)?;
    let rows: Vec<usize> = (0..b.height).filter(|y| b.ink[y * b.width..][..b.width].iter().any(|v| *v > 127)).collect();
    let (Some(&first), Some(&last)) = (rows.first(), rows.last()) else { return Err("the image is empty".into()) };
    let left = (0..b.width).find(|x| (first..=last).any(|y| b.ink[y * b.width + x] > 127)).unwrap_or(0);
    if top <= bottom {
        return Err("the top must be above the bottom".into());
    }
    let unit = (top - bottom) / (last + 1 - first) as f32;
    let g = p.glyphs.get_mut(glyph).ok_or_else(|| format!("no glyph named `{}`", glyph))?;
    g.background = Some(crate::model::Background {
        width: b.width,
        height: b.height,
        ink: std::sync::Arc::new(b.ink),
        left: ((top - bottom) * 0.05).round() - left as f32 * unit,
        bottom: bottom - (b.height - 1 - last) as f32 * unit,
        top: top + first as f32 * unit,
    });
    Ok(format!("Background of {} set", glyph))
}

/// Trace an image into one layer of a glyph; its ink is fitted between `bottom` and `top`.
pub fn trace_into(p: &mut FontProject, glyph: &str, master: &str, image: &[u8], bottom: f32, top: f32) -> Result<String, String> {
    let contours = crate::trace::trace(&crate::trace::read_image(image)?, bottom, top, 0.5)?;
    let l = p.glyphs.get_mut(glyph).ok_or_else(|| format!("no glyph named `{}`", glyph))?.layers.entry(master.to_string()).or_insert_with(|| GlyphLayer::new(master.to_string(), 0.0, Vec::new()));
    let nodes: usize = contours.iter().map(|c| c.nodes.len()).sum();
    let count = contours.len();
    // Side bearings of 5% of the height.
    let side = ((top - bottom) * 0.05).round();
    l.elements = vec![Element::outline("Traced", contours)];
    transform(l, [1.0, 0.0, 0.0, 1.0, side, 0.0]);
    l.advance_width = l.bounds().map_or(0.0, |b| b.2 + side);
    Ok(format!("Traced {}: {} contours, {} nodes", glyph, count, nodes))
}

fn glyph_in_layout(p: &FontProject, name: &str) -> bool {
    let mut text = crate::gsub::layout_to_text(&p.layout);
    if !p.color.raw.is_empty() {
        text += &crate::color_fonts::to_text(&p.color); // tables that name glyphs by number
    }
    text.split(|c: char| !(c.is_ascii_alphanumeric() || "._-".contains(c))).any(|w| w == name)
}

fn rename(p: &mut FontProject, old: &str, new: &str) -> Result<(), String> {
    valid_name(p, new)?;
    if glyph_in_layout(p, old) {
        return Err(format!("`{}` is used by an imported feature or colour table, so it cannot be renamed", old));
    }
    crate::links::rename(p, old, new);
    crate::effects::rename_part(p, old, new);
    let mut g = p.glyphs.remove(old).ok_or_else(|| format!("no glyph named `{}`", old))?;
    g.name = new.to_string();
    p.glyphs.insert(new.to_string(), g);
    let swap = |s: &mut String| {
        if s == old {
            *s = new.to_string();
        }
    };
    p.glyph_order.iter_mut().for_each(swap);
    p.color.rename_glyph(old, Some(new));
    p.info.rename_glyph(old, new);
    p.kerning_classes.values_mut().flatten().for_each(swap);
    for e in p.glyphs.values_mut().flat_map(|g| g.layers.values_mut().chain(g.snapshots.iter_mut().map(|s| &mut s.layer))).flat_map(|l| l.elements.iter_mut()) {
        if let Some(r) = &mut e.component_ref {
            swap(r);
        }
    }
    // A bracket layer names the glyph it takes its shape from.
    for b in p.glyphs.values_mut().flat_map(|g| g.layers.values_mut()).flat_map(|l| l.bracket_layers.iter_mut()) {
        swap(&mut b.name);
    }
    for pairs in std::iter::once(&mut p.kerning_pairs).chain(p.master_kerning.values_mut()) {
        *pairs = std::mem::take(pairs)
            .into_iter()
            .map(|((mut l, mut r), v)| {
                swap(&mut l);
                swap(&mut r);
                ((l, r), v)
            })
            .collect();
    }
    Ok(())
}

/// Between `min` and `max` on `axis`, `glyph` takes the shape of `source`, in every master.
pub fn add_bracket(p: &mut FontProject, glyph: &str, axis: &str, min: f32, max: f32, source: &str) -> Result<(), String> {
    add_swap(p, glyph, &[(axis.to_string(), min, max)], source)
}

/// [`add_bracket`] where every one of the ranges (axis, minimum, maximum) holds.
pub fn add_swap(p: &mut FontProject, glyph: &str, ranges: &[(String, f32, f32)], source: &str) -> Result<(), String> {
    let [(axis, min, max), more @ ..] = ranges else { return Err("a swap needs a range on an axis".into()) };
    let from = p.glyphs.get(source).ok_or_else(|| format!("no glyph named `{}`", source))?.clone();
    let g = p.glyphs.get_mut(glyph).ok_or_else(|| format!("no glyph named `{}`", glyph))?;
    for (m, l) in &mut g.layers {
        if let Some(s) = from.layers.get(m) {
            l.bracket_layers.push(crate::model::BracketLayer {
                name: source.to_string(),
                axis_tag: axis.clone(),
                min_value: *min,
                max_value: *max,
                more: more.to_vec(),
                elements: s.elements.clone(),
                advance_width: s.advance_width,
            });
        }
    }
    Ok(())
}

fn font_action(p: &mut FontProject, id: &str, args: &Args) -> Result<String, String> {
    let text = args.text.trim();
    let filled = || if text.is_empty() { Err("type a value first".to_string()) } else { Ok(text.to_string()) };
    match id {
        "family" => p.family_name = filled()?,
        "designer" => p.designer = text.to_string(),
        "version" => p.version = filled()?,
        _ if crate::font_info::field(id).is_some() => p.info.set_name(crate::font_info::field(id).map_or(0, |f| f.name_id), text),
        "vendor_id" => {
            if text.chars().count() > 4 || !text.chars().all(|c| (' '..='~').contains(&c)) {
                return Err("a vendor ID has at most four plain letters, digits or signs".into());
            }
            p.info.set_vendor(text);
        }
        "embedding" => p.info.fs_type = Some(crate::font_info::rights_from(text)?),
        "grid" if text == "auto" => p.info.grid = None,
        "grid" => p.info.grid = Some(crate::grid::parse(text).ok_or("type units above 0, then into how many parts they are divided, such as: 100 10")?),
        "export_overlaps" => {
            p.info.keep_overlaps = match text {
                "remove" => false,
                "keep" => true,
                _ => return Err("answer remove or keep".into()),
            }
        }
        "export_directions" => {
            p.info.keep_direction = match text {
                "fix" => false,
                "keep" => true,
                _ => return Err("answer fix or keep".into()),
            }
        }
        "export_snapshots" => {
            p.info.keep_snapshots = match text {
                "yes" => true,
                "no" => false,
                _ => return Err("answer yes or no".into()),
            }
        }
        "production_names" => {
            p.info.keep_names = match text {
                "yes" => false,
                "no" => true,
                _ => return Err("answer yes or no".into()),
            }
        }
        "typo_metrics" => {
            p.info.typo_metrics = Some(match text {
                "yes" => true,
                "no" => false,
                _ => return Err("answer yes or no".into()),
            })
        }
        "hhea" => {
            let v = if text == "auto" { [None; 3] } else { [Some(args.n(0)?), Some(args.n(1)?), Some(args.n(2)?)] };
            p.masters.iter_mut().for_each(|m| [m.metrics.hhea_ascender, m.metrics.hhea_descender, m.metrics.hhea_line_gap] = v);
        }
        "win" => {
            let v = if text == "auto" { [None; 2] } else { [Some(args.n(0)?), Some(args.n(1)?)] };
            if v.iter().flatten().any(|v| *v < 0.0) {
                return Err("both Windows values are positive".into());
            }
            p.masters.iter_mut().for_each(|m| [m.metrics.win_ascent, m.metrics.win_descent] = v);
        }
        "underline" => p.underline = Some((args.n(0)?, args.n(1)?)),
        "vertical_line" if text == "auto" => p.vhea = None,
        "vertical_line" => {
            let gap = if args.words.len() > 2 { args.n(2)? } else { 0.0 };
            p.vhea = Some((args.n(0)?, args.n(1)?, gap));
        }
        "kern" => {
            let (l, r, v) = (args.word(0)?.to_string(), args.word(1)?.to_string(), args.n(2)?.round() as i32);
            if i16::try_from(v).is_err() {
                return Err(format!("kerning of {} does not fit in a font: at most 32767", v));
            }
            for n in [&l, &r] {
                if !p.glyphs.contains_key(n) && p.kerning_class(n).is_none() {
                    return Err(format!("no glyph or class named `{}`", n));
                }
            }
            let msg = format!("Kerning {} {} = {}", l, r, v);
            let master = args.words[3..].join(" ");
            if !master.is_empty() {
                if !p.masters.iter().any(|m| m.name == master) {
                    return Err(format!("no master named `{}`", master));
                }
                p.set_kern(&master, (l, r), v);
                return Ok(format!("{} in {}", msg, master));
            }
            let pair = (l, r);
            let default = p.default_master_name();
            p.set_kern(&default, pair.clone(), v);
            // A 0 that overrides a group value stays; any other 0 removes the pair.
            let group = crate::model::pair_through_classes(&pair, &p.classes_of(), |k| (*k != pair).then(|| p.kerning_pairs.get(k).copied()).flatten());
            if v == 0 && group == 0 {
                p.remove_kern(&pair);
            }
            return Ok(msg);
        }
        "kern_group" => return crate::kern_groups::add_to_group(p, args.word(0)?, &args.words[1..]),
        "kern_group_remove" => return crate::kern_groups::remove_from_group(p, args.word(0)?, &args.words[1..]),
        "kern_group_rename" => return crate::kern_groups::rename_group(p, args.word(0)?, args.word(1)?),
        "kern_group_delete" => return crate::kern_groups::delete_group(p, args.word(0)?),
        "kern_scale" => {
            let k = args.n(0)? / 100.0;
            p.kerning_pairs.values_mut().chain(p.master_kerning.values_mut().flat_map(|m| m.values_mut())).for_each(|v| *v = (*v as f32 * k).round() as i32);
        }
        "kern_prune" => {
            let (min, before) = (args.n(0)?.abs() as i32, p.kerning_pairs.len());
            let small: Vec<(String, String)> = p.kerning_pairs.iter().filter(|(k, v)| v.abs() <= min && p.master_kerning.values().all(|m| m.get(*k).map_or(true, |v| v.abs() <= min))).map(|(k, _)| k.clone()).collect();
            small.iter().for_each(|k| p.remove_kern(k));
            return Ok(format!("Removed {} pairs", before - p.kerning_pairs.len()));
        }
        "compose" => return compose(p, &filled()?),
        "new_glyph" => {
            let name = args.word(0)?.to_string();
            valid_name(p, &name)?;
            let width = if args.words.len() > 1 { args.n(1)? } else { 600.0 };
            let mut g = Glyph::new(name.clone(), crate::glyph_db::unicode_for_name(&name));
            for m in &p.masters {
                g.layers.insert(m.name.clone(), GlyphLayer::new(m.name.clone(), width, Vec::new()));
            }
            add_glyph(p, g);
            return Ok(format!("Created {}", name));
        }
        "axis" => {
            let (tag, min, default, max) = (args.word(0)?.to_string(), args.n(1)?, args.n(2)?, args.n(3)?);
            if tag.len() != 4 || !tag.is_ascii() {
                return Err(format!("`{}` is not an axis tag: use four letters, such as wght", tag));
            }
            if !(min <= default && default <= max && min < max) {
                return Err("the values must go up: minimum, default, maximum".into());
            }
            let name = args.words[4.min(args.words.len())..].join(" ");
            let name = if name.is_empty() { tag.clone() } else { name };
            for m in &mut p.masters {
                m.location.entry(tag.clone()).or_insert(default);
            }
            let axis = crate::model::DesignAxis { tag: tag.clone(), name, min, default, max };
            match p.axes.iter_mut().find(|a| a.tag == tag) {
                Some(a) => *a = axis,
                None => p.axes.push(axis),
            }
            let warning = crate::ttf_compiler::avar2_warning(p).map_or(String::new(), |w| format!("\nwarning: {w}. Undo to keep it"));
            return Ok(format!("Axis {} runs from {} to {}{}", tag, num(min), num(max), warning));
        }
        "add_layer" | "remove_layer" => {
            let (glyph, master) = (args.word(0)?.to_string(), args.words[1..].join(" "));
            if id == "add_layer" {
                crate::instances::add_layer(p, &glyph, &master)?;
                return Ok(format!("{} can be drawn in {}", glyph, master));
            }
            crate::instances::remove_layer(p, &glyph, &master)?;
            return Ok(format!("{} follows the other masters in {}", glyph, master));
        }
        "partial_master" => {
            let master = args.words.get(1..).unwrap_or_default().join(" ");
            match args.word(0)? {
                "on" => crate::instances::make_partial(p, &master)?,
                "off" if p.masters.iter().any(|m| m.name == master) => crate::instances::make_full(p, &master),
                "off" => return Err(format!("no master named `{}`", master)),
                _ => return Err("start with on or off".into()),
            }
            return Ok(format!("{} counts for {}", master, if args.word(0)? == "on" { "its own glyphs only" } else { "the whole font" }));
        }
        "add_master" | "add_partial_master" => {
            let (at, name) = crate::instances::parse_location(&filled()?)?;
            crate::instances::add_master(p, &at, &name, id == "add_partial_master")?;
            return Ok(format!("Added master {}", name));
        }
        "remove_master" => return crate::masters::remove(p, &filled()?),
        "rename_master" => {
            let (old, new) = text.split_once('=').ok_or("needs the old and the new name: Bold = Heavy")?;
            return crate::masters::rename(p, old, new);
        }
        "remove_axis" => return crate::masters::remove_axis(p, args.word(0)?),
        "axis_map" => return crate::masters::set_map(p, args.word(0)?, &args.words[1..]),
        "add_glyphs" => return crate::more_glyphs::add(p, &filled()?),
        "copy_glyphs" => {
            let (path, what) = text.split_once('|').unwrap_or((text, ""));
            return crate::more_glyphs::copy(p, path, what);
        }
        "bracket" => {
            let (glyph, last) = (args.word(0)?.to_string(), args.words.len().max(5) - 1);
            let source = args.word(last)?.to_string();
            if last % 3 != 1 {
                return Err("needs axis, min and max for every range, then the source glyph".into());
            }
            let mut ranges: Vec<(String, f32, f32)> = Vec::new();
            for i in (1..last).step_by(3) {
                let (axis, min, max) = (args.word(i)?.to_string(), args.n(i + 1)?, args.n(i + 2)?);
                if !p.axes.iter().any(|a| a.tag == axis) {
                    return Err(format!("the font has no axis `{}`", axis));
                }
                if ranges.iter().any(|r| r.0 == axis) {
                    return Err(format!("needs one range for each axis; `{}` has two", axis));
                }
                if min >= max {
                    return Err("the range must go up: min, then max".into());
                }
                ranges.push((axis, min, max));
            }
            add_swap(p, &glyph, &ranges, &source)?;
            let at: Vec<String> = ranges.iter().map(|(a, lo, hi)| format!("{}from {} to {}", if ranges.len() > 1 { format!("{} ", a) } else { String::new() }, num(*lo), num(*hi))).collect();
            return Ok(format!("{} becomes {} {}", glyph, source, at.join(" and ")));
        }
        "remove_brackets" => {
            let name = filled()?;
            let g = p.glyphs.get_mut(&name).ok_or_else(|| format!("no glyph named `{}`", name))?;
            g.layers.values_mut().for_each(|l| l.bracket_layers.clear());
            return Ok(format!("{} keeps its shape", name));
        }
        "mark_features" => return mark_features(p),
        "proof_pdf" => return crate::pdf::action(p, args.text, std::path::Path::new(""), &p.default_master_name()),
        _ if crate::outputs::ACTIONS.contains(&id) => return crate::outputs::run(p, id, args.text, &p.default_master_name(), std::path::Path::new("")).map(|d| d.line()),
        "joining_features" => return crate::joining::build(p),
        "add_instance" => {
            let (at, name) = crate::instances::parse_location(&filled()?)?;
            if name.is_empty() {
                return Err("give the instance a name, such as: SemiBold wght=600".into());
            }
            crate::instances::Mixer::new(p, &at)?; // checks the axes
            p.instances.retain(|i| i.0 != name);
            let unnamed: Vec<String> = p.stat.iter().filter(|s| !s.values.is_empty()).flat_map(|s| at.iter().filter(|(t, v)| !s.names(t, **v))).map(|(t, v)| format!("{}={}", t, num(*v))).collect();
            p.instances.push((name.clone(), at));
            let hint = if unnamed.is_empty() { String::new() } else { format!("\nwarning: the style names (STAT) this font was opened with have none for {}. `stat_auto` makes new ones from the instances", unnamed.join(", ")) };
            return Ok(format!("Instance {} is set{}", name, hint));
        }
        "remove_instance" => {
            let (name, before) = (filled()?, p.instances.len());
            p.instances.retain(|i| i.0 != name);
            return if p.instances.len() < before { Ok(format!("Removed instance {}", name)) } else { Err(format!("no instance named `{}`", name)) };
        }
        "stat_auto" => {
            return match p.stat.take() {
                Some(_) => Ok("Style names now come from the instances and masters".into()),
                None => Err("needs style names from an opened font; they already come from the instances and masters".into()),
            };
        }
        "export_instances" => {
            let made = crate::instances::export_all(p, std::path::Path::new(&filled()?))?;
            return Ok(std::iter::once(format!("Wrote {} fonts", made.len())).chain(crate::instances::left_out(p)).collect::<Vec<_>>().join("; "));
        }
        "upm" => {
            let to = args.n(0)?;
            if !(16.0..=16384.0).contains(&to) {
                return Err("units per em must be between 16 and 16384".into());
            }
            let k = to / p.masters.first().map(|m| m.metrics.upm).unwrap_or(to);
            if !p.layout.pos_lookups.is_empty() || !p.color.raw.is_empty() {
                return Err("this font has imported positioning or colour data that cannot be rescaled yet".into());
            }
            for l in p.glyphs.values_mut().flat_map(|g| g.layers.values_mut().chain(g.snapshots.iter_mut().map(|s| &mut s.layer))) {
                transform(l, [k, 0.0, 0.0, k, 0.0, 0.0]);
                crate::effects::scale(l, k);
                // Component scales are relative to an equally scaled target.
                l.elements.iter_mut().filter(|e| e.component_ref.is_some()).for_each(|e| e.scale = e.scale.scale(1.0 / k));
                l.advance_width *= k;
            }
            p.kerning_pairs.values_mut().chain(p.master_kerning.values_mut().flat_map(|m| m.values_mut())).for_each(|v| *v = (*v as f32 * k).round() as i32);
            for g in p.font_guides.iter_mut().chain(p.glyphs.values_mut().flat_map(|g| g.layers.values_mut()).flat_map(|l| &mut l.guides)) {
                (g.origin, g.source) = (g.origin.scale(k), String::new());
            }
            p.underline = p.underline.map(|(a, b)| (a * k, b * k));
            p.vhea = p.vhea.map(|(a, b, c)| (a * k, b * k, c * k));
            crate::links::scale(p, k);
            p.info.grid = p.info.grid.and_then(|g| crate::grid::Grid::new(g.units * k, g.parts.into()));
            p.hinting.values_mut().for_each(|s| s.scale(k));
            p.instructions.iter_mut().for_each(|f| f.scale(k));
            p.color.layers.values_mut().flatten().for_each(|l| l.scale(k));
            for m in p.masters.iter_mut().map(|m| &mut m.metrics) {
                for v in [&mut m.upm, &mut m.ascender, &mut m.descender, &mut m.cap_height, &mut m.x_height, &mut m.typo_ascender, &mut m.typo_descender, &mut m.typo_line_gap] {
                    *v *= k;
                }
                for v in [&mut m.hhea_ascender, &mut m.hhea_descender, &mut m.hhea_line_gap, &mut m.win_ascent, &mut m.win_descent].into_iter().flatten() {
                    *v *= k;
                }
            }
        }
        _ => {
            let v = args.n(0)?;
            let only = args.words[1..].join(" ");
            if !only.is_empty() && !p.masters.iter().any(|m| m.name == only) {
                return Err(format!("no master named `{only}`"));
            }
            for m in p.masters.iter_mut().filter(|m| only.is_empty() || m.name == only).map(|m| &mut m.metrics) {
                match id {
                    "ascender" => {
                        (m.ascender, m.typo_ascender) = (v, v);
                        m.hhea_ascender = m.hhea_ascender.map(|_| v);
                    }
                    "descender" => {
                        (m.descender, m.typo_descender) = (v, v);
                        m.hhea_descender = m.hhea_descender.map(|_| v);
                    }
                    "line_gap" => {
                        m.typo_line_gap = v;
                        m.hhea_line_gap = m.hhea_line_gap.map(|_| v);
                    }
                    "cap_height" => m.cap_height = v,
                    "x_height" => m.x_height = v,
                    "italic_angle" => m.italic_angle = v,
                    _ => return Err(format!("unknown action `{}`", id)),
                }
            }
        }
    }
    let title = find(id).map(|a| a.title).unwrap_or(id);
    Ok(format!("{}: {}", title, text))
}

/// The ball actions. A ball is added and changed alike in every master, so they keep interpolating.
fn balls(p: &mut FontProject, id: &str, name: &str, args: &Args) -> Result<String, String> {
    use crate::metaball::{edit, Ball, MOST};
    let number = if id == "metaball_change" || id == "metaball_remove" { args.n(0)? as usize } else { 0 };
    let first = usize::from(id == "metaball_change");
    let ball = if id == "metaball" || id == "metaball_change" {
        let weight = if args.words.len() > first + 3 { args.n(first + 3)? } else { 1.0 };
        let radius = args.n(first + 2)?;
        if !(1.0..=4000.0).contains(&radius) {
            return Err("needs a radius from 1 to 4000".into());
        }
        Some(Ball { at: crate::model::Pt::new(args.n(first)?, args.n(first + 1)?), radius, weight })
    } else {
        None
    };
    let mut layers = p.glyphs.get(name).ok_or("no such glyph")?.layers.clone();
    let mut count = 0;
    for l in layers.values_mut() {
        let found = l.elements.iter().position(|e| !e.balls.is_empty());
        let e = match found {
            Some(i) => &mut l.elements[i],
            None if id == "metaball" => {
                l.elements.push(crate::model::Element::outline("Metaballs", Vec::new()));
                l.elements.last_mut().ok_or("no element")?
            }
            None => return Err(format!("needs balls; {name} has none")),
        };
        if number > e.balls.len() || (id != "metaball" && id != "metaball_freeze" && number == 0) {
            return Err(format!("needs a ball number from 1 to {}", e.balls.len()));
        }
        if id == "metaball" && e.balls.len() >= MOST {
            return Err(format!("needs room: an element holds {MOST} balls"));
        }
        if id == "metaball_freeze" {
            e.balls.clear();
        } else {
            edit(e, |b| match (id, ball) {
                ("metaball", Some(new)) => b.push(new),
                ("metaball_change", Some(new)) => b[number - 1] = new,
                _ => {
                    b.remove(number - 1);
                }
            })?;
        }
        count = e.balls.len();
    }
    for l in layers.values_mut() {
        l.elements.retain(|e| e.name != "Metaballs" || !e.contours.is_empty() || !e.balls.is_empty());
    }
    p.glyphs.get_mut(name).ok_or("no such glyph")?.layers = layers;
    Ok(format!("{name}: {count} ball(s)"))
}

fn one_glyph(p: &mut FontProject, id: &str, name: &str, args: &Args) -> Result<String, String> {
    if id == "next_proposal" || id == "previous_proposal" {
        let (next, at, of) = p.step_proposal(name, id == "next_proposal").ok_or("needs a proposal; none is waiting")?;
        let g = &p.glyphs[next];
        let (note, fits) = g.proposal.as_ref().map_or(("", true), |o| (o.note.as_str(), o.still_fits(&g.layers)));
        return Ok(format!("Proposal {} of {}: {}{}{}{}", at, of, next, if note.is_empty() { "" } else { ": " }, note, if fits { "" } else { " (the glyph changed since)" }));
    }
    match id {
        "rename" => {
            let new = args.word(0)?.to_string();
            rename(p, name, &new)?;
            Ok(format!("Renamed {} to {}", name, new))
        }
        "component_location" => crate::smart::place_component(p, name, &args.words),
        _ if crate::smart::ACTIONS.contains(&id) => crate::smart::run_action(p, id, name, &args.words),
        "metaball" | "metaball_change" | "metaball_remove" | "metaball_freeze" => balls(p, id, name, args),
        "import_svg" => {
            // The path may have spaces in it.
            let (height, rest) = args.text.trim().split_once(char::is_whitespace).ok_or("needs a height, the bottom and a file")?;
            let (_, path) = rest.trim_start().split_once(char::is_whitespace).ok_or("needs a height, the bottom and a file")?;
            let (path, master) = path.rsplit_once(" in=").map_or((path, None), |(p, m)| (p, Some(m.trim())));
            let path = path.trim().trim_matches('"');
            let fit = crate::svg_import::Fit::parse(height)?;
            crate::vector_import::import(p, name, master, path, fit, args.n(1)?).map_err(|e| format!("cannot import {}", e))
        }
        "vertical" => {
            let v = if args.words.first() == Some(&"none") { None } else { Some((args.n(0)?.max(0.0), args.n(1)?)) };
            let master = args.words.get(2..).unwrap_or(&[]).join(" ");
            let g = p.glyphs.get_mut(name).ok_or("no such glyph")?;
            if master.is_empty() {
                g.vertical = v;
                g.layers.values_mut().for_each(|l| l.vertical = None);
            } else {
                g.layers.get_mut(&master).ok_or_else(|| format!("needs a master of {name}; there is no `{master}`"))?.vertical = v;
            }
            Ok(format!("Vertical metrics of {} {}", name, if v.is_some() { "set" } else { "removed" }))
        }
        "unicode" => {
            let mut cps = Vec::new();
            for w in args.words.iter().filter(|w| **w != "none") {
                let v = u32::from_str_radix(w.trim_start_matches("U+"), 16).ok().filter(|v| char::from_u32(*v).is_some());
                cps.push(v.ok_or_else(|| format!("`{}` is not a hexadecimal code point", w))?);
            }
            let g = p.glyphs.get_mut(name).ok_or("no such glyph")?;
            g.unicode = cps.first().copied();
            g.extra_unicodes = cps.into_iter().skip(1).collect();
            let mine = g.all_unicodes();
            let shared: Vec<String> = crate::checks::shared_code_points(p).into_iter().filter(|(u, _)| mine.contains(u)).map(|(u, g)| format!("U+{:04X} ({})", u, g.join(", "))).collect();
            let warning = if shared.is_empty() { String::new() } else { format!("\nwarning: several glyphs share {}: only one of them can be typed", shared.join(", ")) };
            Ok(format!("Code points of {} set{}", name, warning))
        }
        _ => {
            let new = args.word(0)?.to_string();
            valid_name(p, &new)?;
            let mut g = p.glyphs.get(name).cloned().ok_or("no such glyph")?;
            (g.name, g.unicode) = (new.clone(), None);
            g.extra_unicodes.clear();
            if id == "derive" {
                let k = args.n(1)? / 100.0;
                let dy = if args.words.len() > 2 { args.n(2)? } else { 0.0 };
                if k <= 0.0 {
                    return Err("the scale must be above 0".into());
                }
                g.links = Default::default();
                for l in g.layers.values_mut() {
                    transform(l, [k, 0.0, 0.0, k, 0.0, dy]);
                    l.advance_width *= k;
                }
            }
            if let Some(l) = p.color.layers.get(name).cloned().filter(|_| id == "duplicate") {
                p.color.layers.insert(new.clone(), l);
            }
            if let Some(b) = p.color.bitmaps.get(name).cloned().filter(|_| id == "duplicate") {
                p.color.bitmaps.insert(new.clone(), b);
            }
            add_glyph(p, g);
            Ok(format!("Made {} from {}", new, name))
        }
    }
}

/// Place components on already edited parts so that the glyph looks like its last element, the
/// edited outline; the elements before it are the original ones. `None` when no offset does that.
fn refit_parts(p: &FontProject, master: &str, mut both: GlyphLayer) -> Option<GlyphLayer> {
    let goal: Vec<Contour> = both.elements.pop()?.contours;
    let mut at = 0;
    for e in &mut both.elements {
        let own = e.contours.len();
        e.contours = goal.get(at..at + own)?.to_vec();
        at += own;
        let Some(target) = &e.component_ref else { continue };
        let layer = p.glyphs.get(target)?.layers.get(master)?;
        let part = crate::ttf_compiler::resolved_layer_contours(p, layer, master, 1);
        let want = goal.get(at..at + part.len())?;
        at += part.len();
        let (Some(a), Some(b)) = (part.first().and_then(|c| c.nodes.first()), want.first().and_then(|c| c.nodes.first())) else { continue };
        let s = e.scale;
        let o = Pt::new(b.pt.x - a.pt.x * s.x, b.pt.y - a.pt.y * s.y);
        let fits = part.iter().zip(want).all(|(c, d)| {
            c.nodes.len() == d.nodes.len() && c.nodes.iter().zip(&d.nodes).all(|(m, n)| (m.pt.x * s.x + o.x - n.pt.x).abs() < 0.6 && (m.pt.y * s.y + o.y - n.pt.y).abs() < 0.6)
        });
        if !fits {
            return None;
        }
        e.offset = o;
    }
    (at == goal.len()).then_some(both)
}

/// Named drawings kept in the glyph: of every master, or of the one after `in=`.
fn snapshots(p: &mut FontProject, id: &str, text: &str, glyphs: &[String]) -> Result<String, String> {
    let (name, only) = match text.trim() {
        t if t.starts_with("in=") => ("", Some(t[3..].trim())),
        t => t.split_once(" in=").map_or((t, None), |(n, m)| (n.trim(), Some(m.trim()))),
    };
    if let Some(m) = only.filter(|m| !p.masters.iter().any(|x| x.name == *m)) {
        return Err(format!("no master named `{m}`"));
    }
    if id == "snapshot_list" {
        let line = |g: &Glyph| {
            let mut all: Vec<(&str, Vec<&str>)> = Vec::new();
            for s in &g.snapshots {
                match all.iter_mut().find(|a| a.0 == s.name) {
                    Some(a) => a.1.push(&s.layer.master_name),
                    None => all.push((&s.name, vec![&s.layer.master_name])),
                }
            }
            let all: Vec<String> = all.iter().map(|(n, m)| format!("{} ({})", n, m.join(", "))).collect();
            format!("{}: {}", g.name, if all.is_empty() { "none".to_string() } else { all.join(", ") })
        };
        return Ok(glyphs.iter().filter_map(|n| p.glyphs.get(n)).map(line).collect::<Vec<_>>().join(" · "));
    }
    if name.is_empty() {
        return Err("needs a snapshot name".into());
    }
    let is_it = |s: &crate::model::SnapshotLayer| s.name == name && only.is_none_or(|m| s.layer.master_name == m);
    if id == "snapshot_restore" {
        // Look first: nothing changes when a part of it is gone.
        for s in glyphs.iter().filter_map(|n| p.glyphs.get(n)).flat_map(|g| g.snapshots.iter().filter(|s| is_it(s))) {
            if let Some(r) = s.layer.elements.iter().filter_map(|e| e.component_ref.as_ref()).find(|r| !p.glyphs.contains_key(*r)) {
                return Err(format!("`{name}` has a component of `{r}`, which the font no longer has"));
            }
        }
    }
    let masters: Vec<String> = p.masters.iter().map(|m| m.name.clone()).collect();
    let mut count = 0usize;
    for g in glyphs.iter().filter_map(|n| p.glyphs.get(n).cloned()).collect::<Vec<_>>() {
        let mut g = g;
        let was = g.clone();
        match id {
            "snapshot_save" => {
                let now: Vec<GlyphLayer> = g.layers.iter().filter(|(k, _)| masters.contains(k) && only.is_none_or(|m| m == k.as_str())).map(|(k, l)| GlyphLayer { master_name: k.clone(), ..l.clone() }).collect();
                if !now.is_empty() {
                    g.snapshots.retain(|s| !is_it(s));
                    g.snapshots.extend(now.into_iter().map(|layer| crate::model::SnapshotLayer { name: name.to_string(), layer }));
                    count += 1;
                }
            }
            "snapshot_restore" => {
                let found: Vec<GlyphLayer> = g.snapshots.iter().filter(|s| is_it(s) && masters.contains(&s.layer.master_name)).map(|s| s.layer.clone()).collect();
                count += !found.is_empty() as usize;
                g.layers.extend(found.into_iter().map(|l| (l.master_name.clone(), l)));
            }
            _ => {
                g.snapshots.retain(|s| !is_it(s));
                count += (g != was) as usize;
            }
        }
        if g != was {
            p.glyphs.insert(g.name.clone(), g);
        }
    }
    if count == 0 && id != "snapshot_save" {
        return Err(format!("no snapshot named `{}`{}", name, only.map_or(String::new(), |m| format!(" of {m}"))));
    }
    let done = match id {
        "snapshot_save" => "Saved",
        "snapshot_restore" => "Restored",
        _ => "Deleted",
    };
    Ok(format!("{} snapshot `{}` of {} glyph(s){}", done, name, count, only.map_or(String::new(), |m| format!(" in {m}"))))
}

/// Run an action on the named glyphs in every master (compatible masters stay compatible), and
/// let linked glyphs follow. Nothing is changed when it fails.
pub fn run(p: &mut FontProject, id: &str, text: &str, glyphs: &[String]) -> Result<String, String> {
    let mut links = crate::links::Watch::new(p);
    let done = run_alone(p, id, text, glyphs)?;
    let more = links.settle(p).text();
    Ok(if more.is_empty() { done } else { format!("{}; {}", done, more) })
}

/// The same without the linked glyphs, for callers that look after them.
pub(crate) fn run_alone(p: &mut FontProject, id: &str, text: &str, glyphs: &[String]) -> Result<String, String> {
    let act = find(id).ok_or_else(|| format!("unknown action `{}`", id))?;
    let args = Args { text, words: text.split_whitespace().collect() };
    let err = |e: String| format!("{}: {}", act.title, e);
    match act.group {
        "Instructions" if matches!(id, "tt_hints_auto" | "tt_hint" | "tt_set_hint" | "tt_move_hint" | "tt_unhint") => return crate::tt_commands::run_action(p, id, text, glyphs).map_err(err),
        "Instructions" => return crate::tt_code::run_action(p, id, text, glyphs).map_err(err),
        "Live filter" => return crate::effects::run_action(p, id, text, glyphs).map_err(err),
        "Hinting" => return crate::hints::run_action(p, id, &args.words, glyphs).map_err(err),
        "Colour" => return crate::color_fonts::run_action(p, id, &args.words, glyphs).map_err(err),
        "Sketch" => return crate::sketch::run_action(p, id, &args.words, glyphs).map_err(err),
        _ => {}
    }
    if id.starts_with("snapshot_") {
        return snapshots(p, id, text, glyphs).map_err(err);
    }
    if matches!(id, "tag_add" | "tag_remove" | "save_filter" | "remove_filter") {
        return crate::filters::run_action(p, id, text, glyphs).map_err(err);
    }
    if matches!(id, "save_profile" | "remove_profile" | "export_profile") {
        return crate::export::run_action(p, id, text).map_err(err);
    }
    if id == "line_info" {
        return crate::line::describe(p, &p.default_master_name(), text).map_err(err);
    }
    if matches!(id, "link" | "unlink" | "update_links" | "recipe") {
        return crate::links::run_action(p, id, text, glyphs).map_err(err);
    }
    if matches!(id, "export_glyph" | "production_name") {
        if id == "production_name" && glyphs.len() != 1 {
            return Err(err("choose one glyph".into()));
        }
        return crate::glyph_meta::run_action(p, id, text, glyphs).map(|m| format!("{}: {}", act.title, m)).map_err(err);
    }
    if id == "set_anchor" && args.words.len() == 1 {
        let mut next = p.clone();
        for g in glyphs {
            crate::parts::fit_anchor(&mut next, g, args.words[0]).map_err(err)?;
        }
        *p = next;
        return Ok(format!("{}: {} glyph(s)", act.title, glyphs.len()));
    }
    if crate::shapes::ACTIONS.contains(&id) {
        return crate::shapes::run_action(p, id, &args.words, glyphs).map(|m| if id == "list_shapes" { m } else { format!("{}: {}", act.title, m) }).map_err(err);
    }
    if crate::guides::ACTIONS.contains(&id) {
        return crate::guides::run_action(p, id, &args.words, glyphs).map(|m| if id == "list_guides" { m } else { format!("{}: {}", act.title, m) }).map_err(err);
    }
    if crate::parts::ACTIONS.contains(&id) {
        return crate::parts::run_action(p, id, &args.words, glyphs).map(|m| if id == "attached_marks" { m } else { format!("{}: {}", act.title, m) }).map_err(err);
    }
    if id == "ligature_carets" {
        return crate::carets::run_action(p, args.word(0).map_err(err)?, glyphs).map(|m| format!("{}: {}", act.title, m)).map_err(err);
    }
    if id == "ligature_anchors" {
        return crate::lig_anchors::run_action(p, &args.words, glyphs).map(|m| format!("{}: {}", act.title, m)).map_err(err);
    }
    if id == "component_align" {
        return crate::align::run_action(p, &args.words, glyphs).map(|m| format!("{}: {}", act.title, m)).map_err(err);
    }
    if is_font_wide(act) {
        return font_action(p, id, &args).map_err(err);
    }
    if single_glyph(act) {
        let [name] = glyphs else { return Err(err("choose one glyph".into())) };
        return one_glyph(p, id, name, &args).map_err(err);
    }
    if id == "accept_proposal" || id == "discard_proposal" {
        let (mut done, mut stale) = (0, Vec::new());
        for name in glyphs {
            let Some(g) = p.glyphs.get_mut(name) else { continue };
            let Some(offer) = &g.proposal else { continue };
            if id == "accept_proposal" {
                if !offer.still_fits(&g.layers) {
                    stale.push(name.clone());
                    continue;
                }
                g.layers = offer.layers.clone();
            }
            g.proposal = None;
            done += 1;
        }
        return match (done, stale.is_empty()) {
            (0, true) => Err(err("needs a proposal; there is none here".into())),
            (0, false) => Err(err(format!("needs a fresh proposal: {} changed since; discard it", stale.join(", ")))),
            (_, true) => Ok(format!("{}: {} glyph(s)", act.title, done)),
            (_, false) => Ok(format!("{}: {} glyph(s); left alone, changed since: {}", act.title, done, stale.join(", "))),
        };
    }
    if id == "match_masters" {
        return crate::master_match::run_action(p, text, glyphs).map(|m| format!("{}: {}", act.title, m)).map_err(err);
    }
    if id == "reinterpolate" {
        return crate::reinterpolate::run_action(p, text, glyphs).map(|m| format!("{}: {}", act.title, m)).map_err(err);
    }
    if id == "audit_fix" {
        let (mut fixed, mut glyphs_fixed, mut left) = (0, 0, 0);
        for name in glyphs {
            let g = p.glyphs.get_mut(name).ok_or_else(|| err(format!("no glyph named `{}`", name)))?;
            let (done, open) = crate::audit::fix(g);
            (fixed, glyphs_fixed, left) = (fixed + done, glyphs_fixed + usize::from(done > 0), left + open);
        }
        let rest = if left > 0 { format!("; {} left to look at", left) } else { String::new() };
        return Ok(match fixed {
            0 => format!("{}: nothing to repair safely{}", act.title, rest),
            _ => format!("{}: {} repairs in {} glyph(s){}", act.title, fixed, glyphs_fixed, rest),
        });
    }
    if id == "label" || id == "clear_background" {
        let word = args.words.first().copied().unwrap_or("none");
        let color = LABELS.iter().find(|l| l.0 == word).map(|l| l.1);
        if id == "label" && color.is_none() && word != "none" {
            return Err(err(format!("`{}` is not a label colour", word)));
        }
        let mut n = 0;
        for name in glyphs {
            let Some(g) = p.glyphs.get_mut(name) else { continue };
            if id == "label" {
                g.mark_color = color;
            } else {
                g.background = None;
            }
            n += 1;
        }
        return Ok(format!("{}: {} glyphs", act.title, n));
    }
    if id == "background_bdf" {
        return crate::bdf::background(p, text, glyphs).map_err(err);
    }
    if id == "delete_glyph" {
        for n in glyphs {
            let user = p.glyphs.values().find(|g| !glyphs.contains(&g.name) && g.layers.values().flat_map(|l| &l.elements).any(|e| e.component_ref.as_ref() == Some(n)));
            if let Some(u) = user {
                return Err(err(format!("`{}` is a component of `{}`", n, u.name)));
            }
            let swapped = p.glyphs.values().find(|g| !glyphs.contains(&g.name) && g.layers.values().flat_map(|l| &l.bracket_layers).any(|b| b.name == *n));
            if let Some(u) = swapped {
                return Err(err(format!("`{}` is the bracket layer source of `{}`", n, u.name)));
            }
            if let Some(u) = crate::effects::user_of_part(p, n, glyphs) {
                return Err(err(format!("`{}` is the corner shape of a live filter of `{}`", n, u)));
            }
            if let Some(u) = crate::links::user_of(p, n, glyphs) {
                return Err(err(format!("`{}` has a link to `{}`; unlink it first", u, n)));
            }
        }
        p.glyphs.retain(|n, _| !glyphs.contains(n));
        p.glyph_order.retain(|n| !glyphs.contains(n));
        for pairs in std::iter::once(&mut p.kerning_pairs).chain(p.master_kerning.values_mut()) {
            pairs.retain(|(l, r), _| !glyphs.contains(l) && !glyphs.contains(r));
        }
        p.kerning_classes.values_mut().for_each(|m| m.retain(|n| !glyphs.contains(n)));
        glyphs.iter().for_each(|n| p.color.rename_glyph(n, None));
        return Ok(format!("Deleted {} glyph{}", glyphs.len(), if glyphs.len() == 1 { "" } else { "s" }));
    }
    // Bearings are those of the drawing with its components, along the slant of an italic.
    let edit = |layer: &mut GlyphLayer, master: &str| match id {
        "lsb" => Ok(crate::links::put_in(p, layer, master, 0, args.n(0)?)),
        "rsb" => Ok(crate::links::put_in(p, layer, master, 1, args.n(0)?)),
        "center" => {
            let [Some(l), Some(r), _] = crate::links::measure_layer(p, layer, master) else { return Ok(false) };
            let width = layer.advance_width;
            let moved = (l - r).abs() > 0.02 && crate::links::put_in(p, layer, master, 0, (l + r) * 0.5);
            layer.advance_width = width;
            Ok(moved)
        }
        _ => edit_layer(id, layer, &args),
    };
    // Work on copies, so an error in the middle leaves the font alone.
    let mut done: Vec<Glyph> = Vec::new();
    // Glyphs whose parts are edited in the same run: what they should look like afterwards.
    let mut wanted: Vec<(String, String, GlyphLayer)> = Vec::new();
    let listed: std::collections::HashSet<&String> = glyphs.iter().collect();
    for n in glyphs {
        let Some(mut g) = p.glyphs.get(n).cloned() else { return Err(err(format!("no glyph named `{}`", n))) };
        let mut changed = false;
        for (master, layer) in g.layers.iter_mut() {
            if id == "decompose" {
                // Live filters stay live.
                let flat = if crate::effects::has_filters(layer) { crate::effects::decompose(p, layer, master) } else { crate::ttf_compiler::flatten_layer_components(p, layer, master) };
                changed |= flat != *layer;
                *layer = flat;
            } else {
                if glyphs.len() > 1 && layer.elements.iter().any(|e| e.component_ref.as_ref().is_some_and(|r| listed.contains(r))) {
                    let mut flat = crate::ttf_compiler::flatten_layer_components(p, layer, master);
                    if edit(&mut flat, master).is_ok() {
                        wanted.push((n.clone(), master.clone(), GlyphLayer { elements: [&layer.elements[..], &flat.elements[..]].concat(), hints: if layer.hints.is_empty() { Vec::new() } else { flat.hints.clone() }, ..flat }));
                    }
                }
                // Slanting or rotating a component needs its outline.
                if matches!(id, "rotate" | "slant" | "flip_h" | "flip_v") {
                    *layer = if crate::effects::has_filters(layer) { crate::effects::decompose(p, layer, master) } else { crate::ttf_compiler::flatten_layer_components(p, layer, master) };
                }
                let width = layer.advance_width;
                match edit(layer, master) {
                    Ok(_) if layer.advance_width != width && !(0.0..=crate::checks::MAX_WIDTH).contains(&layer.advance_width) => {
                        return Err(err(format!("the width of `{}` would be {}: it must be from 0 to {}", n, layer.advance_width, crate::checks::MAX_WIDTH)));
                    }
                    Ok(c) => changed |= c,
                    // A whole-font run skips glyphs the action does not fit.
                    Err(e) if glyphs.len() > 1 && e.starts_with("needs ") => {}
                    Err(e) => return Err(err(e)),
                }
            }
        }
        if changed {
            done.push(g);
        }
    }
    // Merging and the like can leave masters with different points.
    let fits = |g: &Glyph| {
        let layers: Vec<&GlyphLayer> = g.layers.values().collect();
        layers.windows(2).all(|w| crate::variations::can_interpolate(w[0], w[1]))
    };
    let broken: Vec<&str> = done.iter().filter(|g| !fits(g) && p.glyphs.get(&g.name).is_some_and(fits)).map(|g| g.name.as_str()).collect();
    let warning = match broken.as_slice() {
        [] => String::new(),
        names => format!("\nwarning: the masters no longer interpolate in {}{}. Undo, or make them match", names[..names.len().min(8)].join(", "), if names.len() > 8 { " and more" } else { "" }),
    };
    let n = done.len();
    for g in done {
        p.glyphs.insert(g.name.clone(), g);
    }
    // Parts of parts first.
    fn depth(p: &FontProject, name: &str, left: usize) -> usize {
        let parts = p.glyphs.get(name).into_iter().flat_map(|g| g.layers.values().next()).flat_map(|l| &l.elements).filter_map(|e| e.component_ref.as_ref());
        if left == 0 { 0 } else { parts.map(|r| 1 + depth(p, r, left - 1)).max().unwrap_or(0) }
    }
    wanted.sort_by_cached_key(|w| depth(p, &w.0, 8));
    for (name, master, both) in wanted {
        if let Some(l) = refit_parts(p, &master, both) {
            if let Some(g) = p.glyphs.get_mut(&name) {
                g.layers.insert(master, l);
            }
        }
    }
    Ok(match (n, glyphs) {
        (0, _) => format!("{}: nothing to change", act.title),
        (_, [one]) => format!("{}: {}", act.title, one),
        _ => format!("{}: {} of {} glyphs", act.title, n, glyphs.len()),
    } + &warning)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn font() -> FontProject {
        let mut p = FontProject::new("Test");
        for (name, cp, rect) in [("e", 0x65, (50.0, 0.0, 450.0, 500.0)), ("E", 0x45, (50.0, 0.0, 450.0, 700.0)), ("acutecomb", 0x301, (-100.0, 560.0, 0.0, 700.0))] {
            let mut g = Glyph::new(name, Some(cp));
            for m in ["Thin", "Regular", "Black"] {
                g.layers.insert(m.into(), GlyphLayer::new(m, 500.0, vec![Element::outline("o", vec![Contour::rect(rect.0, rect.1, rect.2, rect.3)])]));
            }
            p.glyphs.insert(name.into(), g);
        }
        for m in &mut p.masters {
            m.metrics.x_height = 500.0;
        }
        p
    }

    #[test]
    fn every_action_runs_with_its_default_values_or_explains_why_not() {
        for act in ACTIONS {
            let mut p = font();
            // The proof is a file: keep it out of the working folder.
            let file = std::env::temp_dir().join(format!("gf-default-{}.pdf", std::process::id()));
            let values = act.default.replace("proof.pdf", &file.to_string_lossy());
            let r = run(&mut p, act.id, &values, &["e".to_string()]);
            let _ = std::fs::remove_file(&file);
            if let Err(e) = r {
                assert!(e.starts_with(act.title), "{}: {}", act.id, e);
                assert_eq!(p, font(), "{} changed the font although it failed", act.id);
                assert!(act.default.is_empty() || matches!(act.id, "live_corner_part" | "live_skin" | "live_set" | "live_move" | "live_remove" | "import_svg" | "kern" | "bracket" | "remove_brackets" | "tt_set_hint" | "tt_move_hint" | "tt_unhint" | "color_set" | "color_gradient" | "color_place" | "color_group" | "color_vary" | "sketch_to_outline" | "color_move" | "color_remove" | "color_blend" | "snapshot_restore" | "snapshot_delete" | "palette_color" | "component_location" | "metaball_change" | "metaball_remove" | "link" | "unlink" | "recipe" | "glyph_place" | "remove_glyph_place" | "ligature_anchors" | "component_align" | "export_glyph" | "production_name" | "production_names" | "export_overlaps" | "export_directions" | "move_shape" | "rename_shape" | "duplicate_shape" | "remove_shape" | "split_shape" | "join_shapes" | "make_shape" | "remove_guide" | "copy_anchors" | "rename_anchor" | "remove_anchor" | "add_component" | "move_component" | "remove_component"), "{}: {}", act.id, e);
            }
        }
        // Where the test install of this run went.
        let _ = std::fs::remove_dir(std::env::temp_dir().join(format!("gf-test-fonts-{}", std::process::id())));
    }

    #[test]
    fn accents_are_built_from_components_above_the_base() {
        let mut p = font();
        assert_eq!(run(&mut p, "compose", "latin1", &[]).unwrap().split(' ').nth(1), Some("2"));
        let at = |p: &FontProject, cp: u32| {
            let g = p.glyphs.values().find(|g| g.unicode == Some(cp)).unwrap();
            g.layers["Regular"].elements[1].offset
        };
        assert_eq!(at(&p, 0xE9), Pt::new(300.0, 0.0));
        assert_eq!(at(&p, 0xC9), Pt::new(300.0, 200.0));
        let name = p.glyphs.values().find(|g| g.unicode == Some(0xE9)).unwrap().name.clone();
        run(&mut p, "decompose", "", &[name.clone()]).unwrap();
        assert_eq!(p.glyphs[&name].layers["Regular"].bounds(), Some((50.0, 0.0, 450.0, 700.0)));
    }

    #[test]
    fn whole_font_edits_do_not_move_components_twice() {
        let mut p = font();
        assert!(run(&mut p, "compose", "\u{e9}", &[]).is_ok());
        let name = p.glyphs.values().find(|g| g.unicode == Some(0xE9)).unwrap().name.clone();
        let all: Vec<String> = p.glyphs.keys().cloned().collect();
        let look = |p: &FontProject| crate::ttf_compiler::flatten_layer_components(p, &p.glyphs[&name].layers["Regular"], "Regular").bounds().unwrap();
        for (id, args, k) in [("move", "10 20", (1.0, 10.0, 20.0)), ("scale", "50 50", (0.5, 0.0, 0.0))] {
            let b = look(&p);
            run(&mut p, id, args, &all).unwrap();
            let c = look(&p);
            for (was, is, d) in [(b.0, c.0, k.1), (b.1, c.1, k.2), (b.2, c.2, k.1), (b.3, c.3, k.2)] {
                assert!((was * k.0 + d - is).abs() < 0.7, "{} {:?} {:?}", id, b, c);
            }
            assert!(p.glyphs[&name].layers["Regular"].elements.iter().all(|e| e.component_ref.is_some()));
        }
    }

    #[test]
    fn the_actions_page_in_the_docs_is_current() {
        assert!(include_str!("../docs/actions.md") == markdown(), "run: glyphforge-codemode --actions > docs/actions.md");
        let mut groups: Vec<&str> = ACTIONS.iter().map(|a| a.group).collect();
        groups.dedup();
        let once: std::collections::BTreeSet<&&str> = groups.iter().collect();
        assert_eq!(groups.len(), once.len(), "actions of one group must stand together");
    }

    #[test]
    fn bracket_sources_follow_rename_and_block_delete() {
        let mut p = font();
        add_bracket(&mut p, "E", "wght", 600.0, 900.0, "e").unwrap();
        run(&mut p, "rename", "e.alt", &["e".to_string()]).unwrap();
        let sources = |p: &FontProject| -> Vec<String> { p.glyphs["E"].layers["Regular"].bracket_layers.iter().map(|b| b.name.clone()).collect() };
        assert_eq!(sources(&p), vec!["e.alt".to_string()]);
        let before = p.clone();
        let err = run(&mut p, "delete_glyph", "", &["e.alt".to_string()]).unwrap_err();
        assert!(err.contains("bracket layer source of `E`"), "{}", err);
        assert_eq!(p, before, "a refused delete must leave the font alone");
        // Deleting the glyph that holds the bracket layer together with its source is fine.
        run(&mut p, "delete_glyph", "", &["E".to_string(), "e.alt".to_string()]).unwrap();
        assert!(!p.glyphs.contains_key("E") && !p.glyphs.contains_key("e.alt"));
    }

    #[test]
    fn metrics_rename_delete_and_rescale() {
        let mut p = font();
        let e = ["e".to_string()];
        run(&mut p, "lsb", "80", &e).unwrap();
        run(&mut p, "rsb", "20", &e).unwrap();
        let l = &p.glyphs["e"].layers["Regular"];
        assert_eq!((l.lsb(), l.rsb(), l.advance_width), (80.0, 20.0, 500.0));
        run(&mut p, "kern", "e E -30", &[]).unwrap();
        run(&mut p, "rename", "e.alt", &e).unwrap();
        assert_eq!(p.kerning_pairs.get(&("e.alt".into(), "E".into())), Some(&-30));
        let upm = p.masters[0].metrics.upm;
        run(&mut p, "upm", &num(upm * 2.0), &[]).unwrap();
        assert_eq!(p.kerning_pairs.get(&("e.alt".into(), "E".into())), Some(&-60));
        assert_eq!(p.glyphs["e.alt"].layers["Regular"].advance_width, 1000.0);
        run(&mut p, "delete_glyph", "", &["E".to_string()]).unwrap();
        assert!(p.kerning_pairs.is_empty() && p.glyphs.len() == 2);
        assert!(run(&mut p, "nope", "", &[]).is_err());
    }

    #[test]
    fn entry_and_exit_anchors_make_a_cursive_feature() {
        let mut p = crate::opentype::seed_demo_project();
        let m = p.default_master_name();
        for (g, u) in [("beh", 0x628u32), ("teh", 0x62A)] {
            run(&mut p, "new_glyph", &format!("{g} 500"), &[]).unwrap();
            p.glyphs.get_mut(g).unwrap().unicode = Some(u);
            let r = crate::codemode::execute_script(&mut p, &format!("set_outline(\"{g}\", \"{m}\", \"M 0 0 L 0 100 L 500 100 L 500 0 Z\")"));
            assert!(r.ok, "{:?}", r.error);
            run(&mut p, "set_anchor", "entry 500 0", &[g.into()]).unwrap();
            run(&mut p, "set_anchor", "exit 0 60", &[g.into()]).unwrap();
        }
        let said = run(&mut p, "mark_features", "", &[]).unwrap();
        assert!(said.contains("2 letters joined"), "{said}");
        let font = crate::ttf_compiler::compile_static_ttf(&p, &m);
        let q = crate::importers::import_ttf_bytes(&font).unwrap();
        let l = q.layout.pos_lookups.iter().find(|l| l.kind == 3).unwrap();
        assert_eq!(l.flag, 9);
        // Again: the same, not twice.
        run(&mut p, "mark_features", "", &[]).unwrap();
        assert_eq!(p.layout.pos_features.iter().filter(|f| f.0 == "curs").count(), 1);
    }

    #[test]
    fn glyph_snapshot_layers_save_restore_and_persist_in_gforge() {
        let mut p = crate::opentype::seed_demo_project();
        let orig_w = p.glyphs["A"].layers["Regular"].advance_width;
        let msg = run(&mut p, "snapshot_save", "v1_orig", &["A".into()]).unwrap();
        assert!(msg.contains("v1_orig"));
        assert_eq!(p.glyphs["A"].snapshots.len(), p.masters.len());

        // Mutate the live glyph layer
        p.glyphs.get_mut("A").unwrap().layers.get_mut("Regular").unwrap().advance_width = orig_w + 150.0;

        // Round-trip through .gforge text serialization
        let saved = crate::project_io::project_to_string(&p);
        let mut loaded = crate::project_io::project_from_str(&saved).unwrap();
        assert_eq!(loaded.glyphs["A"].snapshots, p.glyphs["A"].snapshots);
        assert_eq!(loaded.glyphs["A"].snapshots[0].name, "v1_orig");

        // Restore snapshot and verify original advance_width returns
        run(&mut loaded, "snapshot_restore", "v1_orig", &["A".into()]).unwrap();
        assert_eq!(loaded.glyphs["A"].layers["Regular"].advance_width, orig_w);

        // List & delete
        let listed = run(&mut loaded, "snapshot_list", "", &["A".into()]).unwrap();
        assert!(listed.contains("v1_orig"));
        run(&mut loaded, "snapshot_delete", "v1_orig", &["A".into()]).unwrap();
        assert!(loaded.glyphs["A"].snapshots.is_empty());
    }

    #[test]
    fn snapshots_and_pictures_stay_in_source_files() {
        let dir = std::env::temp_dir().join(format!("glyphforge-snapshots-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for file in ["a.designspace", "a.glyphs", "a.glyphspackage", "a.fontra", "a.gforge", "a.vfj"] {
            let mut p = crate::opentype::seed_demo_project();
            let a = ["A".to_string()];
            run(&mut p, "snapshot_save", "first draft", &a).unwrap();
            run(&mut p, "color_bitmap", "add 64 2 -3 png 89504e47", &a).unwrap();
            let sorted = |p: &FontProject| {
                let mut all: Vec<_> = p.glyphs["A"].snapshots.iter().map(|s| (s.name.clone(), s.layer.master_name.clone(), s.layer.advance_width, crate::proof::contours(p, &s.layer.master_name, "A").len(), s.layer.all_contours().len())).collect();
                all.sort_by(|a, b| a.1.cmp(&b.1));
                all
            };
            let path = dir.join(file);
            let save = |p: &FontProject| match file {
                "a.gforge" => crate::project_io::save_project(p, &path).map(|_| ()),
                "a.vfj" => std::fs::write(&path, crate::opentype::export_vfj_json(p)).map_err(|e| e.to_string()),
                _ => crate::formats_io::save_source(p, "Regular", &path).map(|_| ()),
            };
            save(&p).unwrap();
            let mut back = crate::formats_io::open_any(&path).unwrap();
            assert_eq!(sorted(&back), sorted(&p), "{file}");
            assert_eq!(back.color.bitmaps, p.color.bitmaps, "{file}");
            run(&mut back, "snapshot_restore", "first draft", &a).unwrap();
            // What is deleted does not come back from the file it is saved over.
            run(&mut back, "snapshot_delete", "first draft", &a).unwrap();
            run(&mut back, "color_bitmap", "remove 64", &a).unwrap();
            save(&back).unwrap();
            let again = crate::formats_io::open_any(&path).unwrap();
            assert!(again.glyphs["A"].snapshots.is_empty() && again.color.bitmaps.is_empty(), "{file}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn snapshots_know_their_masters() {
        let mut p = crate::opentype::seed_demo_project();
        let a = ["A".to_string()];
        let width = |p: &FontProject, m: &str| p.glyphs["A"].layers[m].advance_width;
        run(&mut p, "snapshot_save", "first draft", &a).unwrap();
        let was = (width(&p, "Regular"), width(&p, "Black"));
        for m in ["Regular", "Black"] {
            p.glyphs.get_mut("A").unwrap().layers.get_mut(m).unwrap().advance_width += 50.0;
        }
        run(&mut p, "snapshot_restore", "first draft in=Black", &a).unwrap();
        assert_eq!((width(&p, "Regular"), width(&p, "Black")), (was.0 + 50.0, was.1));
        assert!(run(&mut p, "snapshot_restore", "other", &a).is_err());
        assert!(run(&mut p, "snapshot_save", "x in=Nowhere", &a).is_err());
        // They follow a new size and a new master name.
        let upm = p.masters[0].metrics.upm;
        run(&mut p, "upm", &format!("{}", upm * 2.0), &a).unwrap();
        crate::masters::rename(&mut p, "Black", "Heavy").unwrap();
        run(&mut p, "snapshot_restore", "first draft", &a).unwrap();
        assert_eq!((width(&p, "Regular"), width(&p, "Heavy")), (was.0 * 2.0, was.1 * 2.0));
        run(&mut p, "snapshot_delete", "first draft in=Thin", &a).unwrap();
        assert_eq!(p.glyphs["A"].snapshots.len(), p.masters.len() - 1);
    }
}
