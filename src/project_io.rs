//! **GlyphForge native project file** (`.gforge`) — lossless single-file save / load.
//!
//! The format is pretty-printed JSON text (one contour, anchor, guide or kerning pair per
//! line) so a project diffs well in git. It stores **every** field of [`FontProject`]
//! except the session-only undo / redo stacks and the last repeatable command:
//! family, designer, version, axes, masters with their metrics, font guides, kerning pairs
//! and classes, the OpenType feature text, and every glyph with all its layers (elements,
//! contours, node kinds and names, components, live filters, anchors, guides, hints, color
//! layers, Sigma trajectories and bracket layers).
//!
//! Numbers are written with Rust's shortest round-trip formatting, so `f32` coordinates
//! come back bit-identical. Files are written atomically (temp file + rename).

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use crate::importers::{JsonParser, JsonVal};
use crate::font_info::{FontInfo, GlifData, UfoData, UfoLayer};
use crate::model::{
    Stroke,
    Anchor, BracketLayer, ColorLayer, Contour, DesignAxis, Element, ElementKind, FontMetrics,
    FontProject, Glyph, GlyphLayer, Guide, GuideOrientation, Hint, LiveFilter, MasterDef, Node,
    NodeKind, Pt, SigmaTrajectory,
};

/// File extension of the native project format (without the dot).
pub const PROJECT_EXTENSION: &str = "gforge";
const FORMAT_NAME: &str = "glyphforge-project";
const FORMAT_VERSION: u32 = 1;

// =============================================================================
// JSON writing
// =============================================================================

/// Output JSON tree. `Line` variants are printed on a single line, the others one
/// child per line, which keeps the file compact and still line-diffable.
enum J {
    Null,
    Bool(bool),
    Raw(String),
    Str(String),
    Arr(Vec<J>),
    Obj(Vec<(&'static str, J)>),
    /// Object with runtime keys (maps keyed by user strings).
    Map(Vec<(String, J)>),
    LineArr(Vec<J>),
    LineObj(Vec<(&'static str, J)>),
}

fn num(v: f32) -> J {
    if !v.is_finite() {
        return J::Raw("0".into());
    }
    // `{}` prints the shortest text that parses back to the same f32 (and "-0" for -0.0).
    J::Raw(format!("{}", v))
}

fn int(v: i64) -> J {
    J::Raw(v.to_string())
}

fn text(s: &str) -> J {
    J::Str(s.to_string())
}

fn opt_text(s: &Option<String>) -> J {
    s.as_deref().map(text).unwrap_or(J::Null)
}

fn opt_num(v: Option<f32>) -> J {
    v.map(num).unwrap_or(J::Null)
}

fn pt(p: Pt) -> J {
    J::LineArr(vec![num(p.x), num(p.y)])
}

fn rgba(c: [u8; 4]) -> J {
    J::LineArr(c.iter().map(|&b| int(b as i64)).collect())
}

fn write_json_string(out: &mut String, s: &str) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

fn write_json(out: &mut String, v: &J, indent: usize, inline: bool) {
    let pad = |out: &mut String, n: usize| {
        for _ in 0..n {
            out.push_str("  ");
        }
    };
    match v {
        J::Null => out.push_str("null"),
        J::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        J::Raw(r) => out.push_str(r),
        J::Str(s) => write_json_string(out, s),
        J::LineArr(items) => {
            out.push('[');
            for (i, it) in items.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                write_json(out, it, indent, true);
            }
            out.push(']');
        }
        J::LineObj(entries) => {
            out.push('{');
            for (i, (k, it)) in entries.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                write_json_string(out, k);
                out.push_str(": ");
                write_json(out, it, indent, true);
            }
            out.push('}');
        }
        J::Arr(items) if items.is_empty() => out.push_str("[]"),
        J::Obj(entries) if entries.is_empty() => out.push_str("{}"),
        J::Map(entries) if entries.is_empty() => out.push_str("{}"),
        J::Arr(items) if inline => write_json(out, &J::LineArr(shallow(items)), indent, true),
        J::Arr(items) => {
            out.push_str("[\n");
            for (i, it) in items.iter().enumerate() {
                pad(out, indent + 1);
                write_json(out, it, indent + 1, false);
                out.push_str(if i + 1 < items.len() { ",\n" } else { "\n" });
            }
            pad(out, indent);
            out.push(']');
        }
        J::Obj(entries) => {
            write_entries(out, entries.iter().map(|(k, v)| (*k, v)), indent, inline);
        }
        J::Map(entries) => {
            write_entries(out, entries.iter().map(|(k, v)| (k.as_str(), v)), indent, inline);
        }
    }
}

/// Inline printing of a block array: re-wrap the items without cloning their content.
fn shallow(items: &[J]) -> Vec<J> {
    items
        .iter()
        .map(|it| {
            let mut s = String::new();
            write_json(&mut s, it, 0, true);
            J::Raw(s)
        })
        .collect()
}

fn write_entries<'a>(
    out: &mut String,
    entries: impl Iterator<Item = (&'a str, &'a J)>,
    indent: usize,
    inline: bool,
) {
    let entries: Vec<(&str, &J)> = entries.collect();
    if inline {
        out.push('{');
        for (i, (k, it)) in entries.iter().enumerate() {
            if i > 0 {
                out.push_str(", ");
            }
            write_json_string(out, k);
            out.push_str(": ");
            write_json(out, it, indent, true);
        }
        out.push('}');
        return;
    }
    out.push_str("{\n");
    for (i, (k, it)) in entries.iter().enumerate() {
        for _ in 0..=indent {
            out.push_str("  ");
        }
        write_json_string(out, k);
        out.push_str(": ");
        write_json(out, it, indent + 1, false);
        out.push_str(if i + 1 < entries.len() { ",\n" } else { "\n" });
    }
    for _ in 0..indent {
        out.push_str("  ");
    }
    out.push('}');
}

// =============================================================================
// Model -> JSON
// =============================================================================

fn node_kind_code(k: NodeKind) -> &'static str {
    match k {
        NodeKind::Corner => "c",
        NodeKind::Smooth => "s",
        NodeKind::Genius => "g",
        NodeKind::OffCurveCubic => "o",
        NodeKind::OffCurveQuad => "q",
    }
}

fn element_kind_code(k: ElementKind) -> &'static str {
    match k {
        ElementKind::Outline => "outline",
        ElementKind::Component => "component",
        ElementKind::Reference => "reference",
        ElementKind::PowerBrushStroke => "power_brush_stroke",
        ElementKind::LiveFilter => "live_filter",
        ElementKind::SkinElement => "skin_element",
    }
}

fn orientation_code(o: GuideOrientation) -> &'static str {
    match o {
        GuideOrientation::Horizontal => "horizontal",
        GuideOrientation::Vertical => "vertical",
        GuideOrientation::Diagonal => "diagonal",
    }
}

/// `[x, y, kind]`, plus `name` and `selected` only when they are set.
fn node_json(n: &Node) -> J {
    let mut items = vec![num(n.pt.x), num(n.pt.y), text(node_kind_code(n.kind))];
    if n.name.is_some() || n.selected {
        items.push(opt_text(&n.name));
        items.push(J::Bool(n.selected));
    }
    J::LineArr(items)
}

fn contour_json(c: &Contour) -> J {
    J::LineObj(vec![
        ("closed", J::Bool(c.closed)),
        ("nodes", J::LineArr(c.nodes.iter().map(node_json).collect())),
    ])
}

fn filter_json(f: &LiveFilter) -> J {
    match f {
        LiveFilter::Effect(_) => J::LineObj(vec![("type", text("live")), ("def", text(&crate::effects::line(f)))]),
        LiveFilter::SmartCorner { radius, g2_continuity } => J::LineObj(vec![
            ("type", text("smart_corner")),
            ("radius", num(*radius)),
            ("g2_continuity", num(*g2_continuity)),
        ]),
        LiveFilter::InkTrap { depth, width, max_angle_deg, smoothing } => J::LineObj(vec![
            ("type", text("ink_trap")),
            ("depth", num(*depth)),
            ("width", num(*width)),
            ("max_angle_deg", num(*max_angle_deg)),
            ("smoothing", num(*smoothing)),
        ]),
        LiveFilter::PowerBrush { thickness, angle_deg, contrast } => J::LineObj(vec![
            ("type", text("power_brush")),
            ("thickness", num(*thickness)),
            ("angle_deg", num(*angle_deg)),
            ("contrast", num(*contrast)),
        ]),
        LiveFilter::Skin { source_glyph, target_node_index, adapt_orientation } => J::LineObj(vec![
            ("type", text("skin")),
            ("source_glyph", text(source_glyph)),
            ("target_node_index", int(*target_node_index as i64)),
            ("adapt_orientation", J::Bool(*adapt_orientation)),
        ]),
    }
}

/// `wght=700 wdth=90`
fn location_text(at: &BTreeMap<String, f32>) -> String {
    crate::smart::encoded(at)
}

fn location_of(text: &str) -> BTreeMap<String, f32> {
    crate::smart::decoded(text)
}

fn element_json(e: &Element) -> J {
    J::Obj(vec![
        ("name", text(&e.name)),
        ("kind", text(element_kind_code(e.kind))),
        ("component_ref", opt_text(&e.component_ref)),
        ("offset", pt(e.offset)),
        ("scale", pt(e.scale)),
        ("location", text(&location_text(&e.location))),
        ("balls", text(&crate::metaball::to_text(&e.balls))),
        ("visible", J::Bool(e.visible)),
        ("locked", J::Bool(e.locked)),
        ("free", J::Bool(e.free)),
        ("filters", J::Arr(e.filters.iter().map(filter_json).collect())),
        ("contours", J::Arr(e.contours.iter().map(contour_json).collect())),
    ])
}

fn guide_json(g: &Guide) -> J {
    J::LineObj(vec![
        ("name", text(&g.name)),
        ("tag", opt_text(&g.tag)),
        ("origin", pt(g.origin)),
        ("angle_deg", num(g.angle_deg)),
        ("orientation", text(orientation_code(g.orientation))),
        ("is_font_guide", J::Bool(g.is_font_guide)),
        ("locked", J::Bool(g.locked)),
        ("master", opt_text(&g.master)),
        ("source", text(&g.source)),
    ])
}

fn layer_json(key: &str, l: &GlyphLayer) -> J {
    let mut fields = vec![
        ("key", text(key)),
        ("master_name", text(&l.master_name)),
        ("advance_width", num(l.advance_width)),
        ("vertical", text(&l.vertical.map_or(String::new(), |(h, o)| format!("{} {}", h, o)))),
        ("elements", J::Arr(l.elements.iter().map(element_json).collect())),
        (
            "anchors",
            J::Arr(
                l.anchors
                    .iter()
                    .map(|a| J::LineObj(vec![("name", text(&a.name)), ("pt", pt(a.pt))]))
                    .collect(),
            ),
        ),
        ("guides", J::Arr(l.guides.iter().map(guide_json).collect())),
        (
            "hints",
            J::Arr(
                l.hints
                    .iter()
                    .map(|h| {
                        J::LineObj(vec![
                            ("is_vertical", J::Bool(h.is_vertical)),
                            ("position", num(h.position)),
                            ("width", num(h.width)),
                        ])
                    })
                    .collect(),
            ),
        ),
        (
            "color_layers",
            J::Arr(
                l.color_layers
                    .iter()
                    .map(|c| {
                        J::LineObj(vec![
                            ("name", text(&c.name)),
                            ("palette_index", int(c.palette_index as i64)),
                            ("rgba", rgba(c.rgba)),
                            (
                                "element_indices",
                                J::LineArr(c.element_indices.iter().map(|&i| int(i as i64)).collect()),
                            ),
                        ])
                    })
                    .collect(),
            ),
        ),
        (
            "sigma_trajectories",
            J::Arr(
                l.sigma_trajectories
                    .iter()
                    .map(|s| {
                        J::LineObj(vec![
                            ("contour_idx", int(s.contour_idx as i64)),
                            ("node_idx", int(s.node_idx as i64)),
                            ("ctrl1_delta", pt(s.ctrl1_delta)),
                            ("ctrl2_delta", s.ctrl2_delta.map(pt).unwrap_or(J::Null)),
                        ])
                    })
                    .collect(),
            ),
        ),
        (
            "bracket_layers",
            J::Arr(
                l.bracket_layers
                    .iter()
                    .map(|b| {
                        J::Obj(vec![
                            ("name", text(&b.name)),
                            ("axis_tag", text(&b.axis_tag)),
                            ("min_value", num(b.min_value)),
                            ("max_value", num(b.max_value)),
                            ("more", J::LineArr(b.more.iter().map(|(t, lo, hi)| J::LineArr(vec![text(t), num(*lo), num(*hi)])).collect())),
                            ("advance_width", num(b.advance_width)),
                            ("elements", J::Arr(b.elements.iter().map(element_json).collect())),
                        ])
                    })
                    .collect(),
            ),
        ),
    ];
    if !l.sketch.is_empty() {
        let stroke = |s: &Stroke| J::LineObj(vec![("width", num(s.width)), ("closed", J::Bool(s.line.closed)), ("nodes", J::LineArr(s.line.nodes.iter().map(node_json).collect()))]);
        fields.push(("sketch", J::Arr(l.sketch.iter().map(stroke).collect())));
    }
    if !l.filters.is_empty() {
        fields.push(("filters", J::Arr(l.filters.iter().map(filter_json).collect())));
    }
    J::Obj(fields)
}

const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn to_base64(d: &[u8]) -> String {
    let mut s = String::new();
    for c in d.chunks(3) {
        let v = (c[0] as usize) << 16 | (*c.get(1).unwrap_or(&0) as usize) << 8 | *c.get(2).unwrap_or(&0) as usize;
        for k in 0..=c.len() {
            s.push(BASE64[v >> (18 - 6 * k) & 63] as char);
        }
    }
    s
}

fn from_base64(s: &str) -> Vec<u8> {
    let digits: Vec<usize> = s.bytes().filter_map(|b| BASE64.iter().position(|x| *x == b)).collect();
    let mut out = Vec::new();
    for c in digits.chunks(4) {
        let v = c.iter().enumerate().fold(0, |v, (k, d)| v | d << (18 - 6 * k));
        out.extend((0..c.len().saturating_sub(1)).map(|k| (v >> (16 - 8 * k)) as u8));
    }
    out
}

fn background_json(b: &crate::model::Background) -> J {
    J::Obj(vec![
        ("width", int(b.width as i64)),
        ("height", int(b.height as i64)),
        ("left", num(b.left)),
        ("bottom", num(b.bottom)),
        ("top", num(b.top)),
        ("ink", text(&to_base64(&crate::brotli::zlib(&b.ink)))),
    ])
}

fn background_of(v: &JsonVal) -> Option<crate::model::Background> {
    let f = |k: &str| f64_of(v.get(k));
    let (width, height) = (f("width")? as usize, f("height")? as usize);
    let size = width.checked_mul(height).filter(|s| (1..1 << 28).contains(s))?;
    let ink = crate::trace::inflate(from_base64(&get_opt_str(v, "ink")?).get(2..)?, size).filter(|i| i.len() == size)?;
    Some(crate::model::Background { width, height, ink: std::sync::Arc::new(ink), left: f("left")? as f32, bottom: f("bottom")? as f32, top: f("top")? as f32 })
}

fn glyph_json(g: &Glyph) -> J {
    let mut fields = vec![
        ("name", text(&g.name)),
        ("unicode", g.unicode.map(|u| int(u as i64)).unwrap_or(J::Null)),
        (
            "extra_unicodes",
            J::LineArr(g.extra_unicodes.iter().map(|&u| int(u as i64)).collect()),
        ),
        ("instructions", text(&g.instructions.as_ref().map_or(String::new(), |c| crate::tt_code::glyph_to_text(c)))),
        ("tt_commands", text(&g.tt_commands.to_text(None))),
        ("vertical", text(&g.vertical.map_or(String::new(), |(h, o)| format!("{} {}", h, o)))),
        ("left_kern_class", opt_text(&g.left_kern_class)),
        ("right_kern_class", opt_text(&g.right_kern_class)),
        ("mark_color", g.mark_color.map(rgba).unwrap_or(J::Null)),
        ("background", g.background.as_ref().map(background_json).unwrap_or(J::Null)),
        ("layers", J::Arr(g.layers.iter().map(|(k, l)| layer_json(k, l)).collect())),
        ("proposal", g.proposal.as_ref().map_or(J::Null, |p| proposal_json(p))),
    ];
    if !g.tags.is_empty() {
        fields.push(("tags", J::LineArr(g.tags.iter().map(|t| text(t)).collect())));
    }
    if !g.snapshots.is_empty() {
        fields.push(("snapshots", J::Arr(g.snapshots.iter().map(|s| layer_json(&s.name, &s.layer)).collect())));
    }
    if !g.links.is_empty() {
        fields.push(("links", text(&g.links.to_text())));
    }
    if !g.smart.axes.is_empty() {
        fields.push(("smart", text(&g.smart.to_text())));
    }
    if !g.meta.source_name.is_empty() {
        fields.push(("source_name", text(&g.meta.source_name)));
    }
    if g.meta.skip_export {
        fields.push(("skip_export", J::Bool(true)));
    }
    if !g.meta.production.is_empty() {
        fields.push(("production", text(&g.meta.production)));
    }
    J::Obj(fields)
}

fn proposal_json(p: &crate::model::Proposal) -> J {
    let layers = |all: &BTreeMap<String, GlyphLayer>| J::Arr(all.iter().map(|(k, l)| layer_json(k, l)).collect());
    J::Obj(vec![("note", text(&p.note)), ("layers", layers(&p.layers)), ("from", layers(&p.from))])
}

fn proposal_of(v: &JsonVal) -> Result<crate::model::Proposal, String> {
    let read = |k: &str| get_arr(v, k).iter().map(layer_of).collect::<Result<BTreeMap<_, _>, _>>();
    Ok(crate::model::Proposal { note: get_str(v, "note"), layers: read("layers")?, from: read("from")? })
}

/// Key under which source formats keep the snapshots of a glyph.
pub(crate) const SNAPSHOTS: &str = "glyphforge.snapshots";

/// Snapshots as text, for source formats; those of one master when it is given. Empty for none.
pub(crate) fn snapshots_to_text(g: &Glyph, master: Option<&str>) -> String {
    let all: Vec<J> = g.snapshots.iter().filter(|s| master.is_none_or(|m| s.layer.master_name == m)).map(|s| layer_json(&s.name, &s.layer)).collect();
    let mut out = String::new();
    if !all.is_empty() {
        write_json(&mut out, &J::Arr(all), 0, false);
    }
    out
}

/// Reads them back; what cannot be read is left out and noted.
pub(crate) fn snapshots_from_text(glyph: &str, text: &str, notes: &mut Vec<String>) -> Vec<crate::model::SnapshotLayer> {
    if text.is_empty() {
        return Vec::new();
    }
    let read = JsonParser::new(text).parse_val().and_then(|v| match v {
        JsonVal::Arr(all) => all.iter().map(|v| layer_of(v).map(|(name, layer)| crate::model::SnapshotLayer { name, layer })).collect(),
        _ => Err("not a list".into()),
    });
    read.unwrap_or_else(|e| {
        notes.push(format!("the snapshots of {} cannot be read: {}", glyph, e));
        Vec::new()
    })
}

/// A proposal as text, for source formats that keep it next to the glyph.
pub(crate) fn proposal_to_text(p: &crate::model::Proposal) -> String {
    let mut out = String::new();
    write_json(&mut out, &proposal_json(p), 0, false);
    out
}

pub(crate) fn proposal_from_text(text: &str) -> Result<crate::model::Proposal, String> {
    proposal_of(&JsonParser::new(text).parse_val()?)
}

/// The list of shapes for source files, on one line.
pub(crate) fn shapes_to_text(rows: &[crate::shapes::Row]) -> String {
    use crate::shapes::What;
    let row = |r: &crate::shapes::Row| {
        let (kind, more) = match &r.what {
            What::Paths(n) => ("paths", ("count", int(*n as i64))),
            What::Part => ("component", ("count", int(1))),
            What::Balls => ("metaballs", ("count", int(1))),
            What::Hidden(e) => ("hidden", ("shape", element_json(e))),
        };
        let mut fields = vec![("kind", text(kind)), more];
        if !matches!(r.what, What::Hidden(_)) {
            fields.extend([("name", text(&r.name)), ("locked", J::Bool(r.locked)), ("filters", J::Arr(r.filters.iter().map(filter_json).collect()))]);
        }
        J::Obj(fields)
    };
    let mut out = String::new();
    write_json(&mut out, &J::Obj(vec![("shapes", J::Arr(rows.iter().map(row).collect()))]), 0, true);
    out
}

pub(crate) fn shapes_from_text(text: &str) -> Result<Vec<crate::shapes::Row>, String> {
    use crate::shapes::{Row, What};
    let v = JsonParser::new(text).parse_val()?;
    let row = |r: &JsonVal| -> Result<Row, String> {
        let what = match get_str(r, "kind").as_str() {
            "paths" => What::Paths(f64_of(r.get("count")).unwrap_or(0.0) as usize),
            "component" => What::Part,
            "metaballs" => What::Balls,
            "hidden" => What::Hidden(Box::new(Element { visible: false, ..element_of(r.get("shape").ok_or("a hidden shape is missing")?)? })),
            other => return Err(format!("unknown shape `{}`", other)),
        };
        let filters = get_arr(r, "filters").iter().map(filter_of).collect::<Result<_, _>>()?;
        Ok(Row { what, name: get_str(r, "name"), locked: get_bool(r, "locked", false), filters })
    };
    if v.get("shapes").is_none() {
        return Err("no list of shapes".into());
    }
    get_arr(&v, "shapes").iter().map(row).collect()
}

fn metrics_json(m: &FontMetrics) -> J {
    J::Obj(vec![
        ("upm", num(m.upm)),
        ("ascender", num(m.ascender)),
        ("descender", num(m.descender)),
        ("cap_height", num(m.cap_height)),
        ("x_height", num(m.x_height)),
        ("italic_angle", num(m.italic_angle)),
        ("typo_ascender", num(m.typo_ascender)),
        ("typo_descender", num(m.typo_descender)),
        ("typo_line_gap", num(m.typo_line_gap)),
        ("hhea_ascender", opt_num(m.hhea_ascender)),
        ("hhea_descender", opt_num(m.hhea_descender)),
        ("hhea_line_gap", opt_num(m.hhea_line_gap)),
        ("win_ascent", opt_num(m.win_ascent)),
        ("win_descent", opt_num(m.win_descent)),
    ])
}

fn pairs_json(v: &[(String, String)]) -> J {
    J::Arr(v.iter().map(|(k, v)| J::LineArr(vec![text(k), text(v)])).collect())
}

fn info_json(i: &FontInfo) -> J {
    let number = |v: Option<u16>| v.map_or(J::Null, |v| int(v as i64));
    let ufo = |u: &UfoData| {
        J::Obj(vec![
            ("family", text(&u.named.0)),
            ("style", text(&u.named.1)),
            ("info", pairs_json(&u.info)),
            ("lib", pairs_json(&u.lib)),
            ("groups", J::Map(u.groups.iter().map(|(k, v)| (k.clone(), J::LineArr(v.iter().map(|s| text(s)).collect()))).collect())),
            ("layers", J::Arr(u.layers.iter().map(|l| J::Obj(vec![("name", text(&l.name)), ("folder", text(&l.folder)), ("files", pairs_json(&l.files))])).collect())),
            ("glyphs", J::Map(u.glyphs.iter().map(|(n, g)| (n.clone(), J::Obj(vec![("tags", text(&g.tags)), ("lib", pairs_json(&g.lib))]))).collect())),
            ("files", J::Arr(u.files.iter().map(|(n, d)| J::LineArr(vec![text(n), text(&to_base64(d))])).collect())),
        ])
    };
    J::Obj(vec![
        ("names", J::Arr(i.names.iter().map(|(id, v)| J::LineArr(vec![int(*id as i64), text(v)])).collect())),
        ("vendor_id", text(&i.vendor_id)),
        ("fs_type", number(i.fs_type)),
        ("typo_metrics", i.typo_metrics.map_or(J::Null, J::Bool)),
        ("wws", J::Bool(i.wws)),
        ("weight_class", number(i.weight_class)),
        ("width_class", number(i.width_class)),
        ("grid", i.grid.map_or(J::Null, |g| text(&g.text()))),
        ("keep_names", J::Bool(i.keep_names)),
        ("keep_direction", J::Bool(i.keep_direction)),
        ("keep_overlaps", J::Bool(i.keep_overlaps)),
        ("keep_snapshots", J::Bool(i.keep_snapshots)),
        ("glyphs_source", i.glyphs.as_ref().map_or(J::Null, |s| J::Obj(vec![("text", text(&s.text)), ("ids", pairs_json(&s.ids))]))),
        ("ufo", J::Map(i.ufo.iter().map(|(m, u)| (m.clone(), ufo(u))).collect())),
    ])
}

fn pairs_of(v: &JsonVal, key: &str) -> Vec<(String, String)> {
    get_arr(v, key).iter().filter_map(|p| if let Some([JsonVal::Str(k), JsonVal::Str(v)]) = p.as_arr() { Some((k.clone(), v.clone())) } else { None }).collect()
}

fn info_of(v: &JsonVal) -> FontInfo {
    let number = |k: &str| f64_of(v.get(k)).filter(|n| (0.0..65536.0).contains(n)).map(|n| n as u16);
    fn map<'a>(v: &'a JsonVal, k: &str) -> Vec<(String, &'a JsonVal)> {
        v.get(k).and_then(|m| m.as_obj()).unwrap_or(&[]).iter().map(|(k, v)| (k.clone(), v)).collect()
    }
    let ufo = |u: &JsonVal| UfoData {
        named: (get_str(u, "family"), get_str(u, "style")),
        info: pairs_of(u, "info"),
        lib: pairs_of(u, "lib"),
        groups: map(u, "groups").into_iter().map(|(k, v)| (k, v.as_arr().unwrap_or(&[]).iter().filter_map(|m| m.as_str().map(String::from)).collect())).collect(),
        layers: get_arr(u, "layers").iter().map(|l| UfoLayer { name: get_str(l, "name"), folder: get_str(l, "folder"), files: pairs_of(l, "files") }).collect(),
        glyphs: map(u, "glyphs").into_iter().map(|(k, g)| (k, GlifData { tags: get_str(g, "tags"), lib: pairs_of(g, "lib") })).collect(),
        files: pairs_of(u, "files").into_iter().map(|(k, d)| (k, from_base64(&d))).collect(),
    };
    FontInfo {
        names: get_arr(v, "names").iter().filter_map(|p| if let Some([JsonVal::Num(id), JsonVal::Str(t)]) = p.as_arr() { Some((*id as u16, t.clone())) } else { None }).collect(),
        vendor_id: get_str(v, "vendor_id"),
        fs_type: number("fs_type"),
        typo_metrics: v.get("typo_metrics").and_then(|b| if let JsonVal::Bool(b) = b { Some(*b) } else { None }),
        wws: matches!(v.get("wws"), Some(JsonVal::Bool(true))),
        weight_class: number("weight_class"),
        width_class: number("width_class"),
        grid: crate::grid::parse(&get_str(v, "grid")),
        keep_names: matches!(v.get("keep_names"), Some(JsonVal::Bool(true))),
        keep_direction: matches!(v.get("keep_direction"), Some(JsonVal::Bool(true))),
        keep_overlaps: matches!(v.get("keep_overlaps"), Some(JsonVal::Bool(true))),
        keep_snapshots: matches!(v.get("keep_snapshots"), Some(JsonVal::Bool(true))),
        glyphs: v.get("glyphs_source").filter(|s| s.get("text").is_some()).map(|s| std::sync::Arc::new(crate::glyphs_keep::Source { text: get_str(s, "text"), ids: pairs_of(s, "ids") })),
        ufo: map(v, "ufo").into_iter().map(|(m, u)| (m, ufo(u).into())).collect(),
    }
}

/// Serialize a project to the `.gforge` JSON text.
pub fn project_to_string(project: &FontProject) -> String {
    let root = J::Obj(vec![
        ("format", text(FORMAT_NAME)),
        ("format_version", int(FORMAT_VERSION as i64)),
        ("family_name", text(&project.family_name)),
        ("designer", text(&project.designer)),
        ("version", text(&project.version)),
        ("info", info_json(&project.info)),
        (
            "axes",
            J::Arr(
                project
                    .axes
                    .iter()
                    .map(|a| {
                        J::LineObj(vec![
                            ("tag", text(&a.tag)),
                            ("name", text(&a.name)),
                            ("min", num(a.min)),
                            ("default", num(a.default)),
                            ("max", num(a.max)),
                        ])
                    })
                    .collect(),
            ),
        ),
        (
            "masters",
            J::Arr(
                project
                    .masters
                    .iter()
                    .map(|m| {
                        J::Obj(vec![
                            ("name", text(&m.name)),
                            (
                                "location",
                                J::LineArr(
                                    m.location
                                        .iter()
                                        .map(|(k, v)| J::LineArr(vec![text(k), num(*v)]))
                                        .collect(),
                                ),
                            ),
                            ("metrics", metrics_json(&m.metrics)),
                            ("partial", J::Bool(m.partial)),
                        ])
                    })
                    .collect(),
            ),
        ),
        ("font_guides", J::Arr(project.font_guides.iter().map(guide_json).collect())),
        (
            "kerning_classes",
            J::Map(
                project
                    .kerning_classes
                    .iter()
                    .map(|(k, v)| (k.clone(), J::LineArr(v.iter().map(|s| text(s)).collect())))
                    .collect(),
            ),
        ),
        (
            "kerning_pairs",
            J::Arr(
                project
                    .kerning_pairs
                    .iter()
                    .map(|((l, r), v)| J::LineArr(vec![text(l), text(r), int(*v as i64)]))
                    .collect(),
            ),
        ),
        (
            "master_kerning",
            J::Arr(
                project
                    .master_kerning
                    .iter()
                    .flat_map(|(m, k)| k.iter().map(move |((l, r), v)| J::LineArr(vec![text(m), text(l), text(r), int(*v as i64)])))
                    .collect(),
            ),
        ),
        ("opentype_fea", text(&project.opentype_fea)),
        ("layout", text(&crate::gsub::layout_to_text(&project.layout))),
        (
            "instances",
            text(
                &project
                    .instances
                    .iter()
                    .map(|(n, loc)| format!("{}\t{}", n, loc.iter().map(|(t, v)| format!("{}={}", t, v)).collect::<Vec<_>>().join(" ")))
                    .collect::<Vec<_>>()
                    .join("\n"),
            ),
        ),
        ("stat", text(&crate::stat::to_text(&project.stat))),
        ("glyph_order", text(&project.glyph_order.join("\n"))),
        ("hinting", text(&crate::hints::to_text(&project.hinting))),
        ("instructions", text(&crate::tt_code::to_text(&project.instructions))),
        ("color", text(&crate::color_fonts::to_text(&project.color))),
        ("filters", text(&crate::filters::to_text(&project.filters))),
        ("profiles", text(&crate::export::to_text(&project.profiles))),
        ("underline", text(&project.underline.map(|(a, b)| format!("{} {}", a, b)).unwrap_or_default())),
        ("vhea", text(&project.vhea.map(|(a, b, c)| format!("{} {} {}", a, b, c)).unwrap_or_default())),
        (
            "axis_maps",
            text(
                &project
                    .axis_maps
                    .iter()
                    .map(|(tag, m)| format!("{}:{}", tag, m.iter().map(|(a, b)| format!("{},{}", a, b)).collect::<Vec<_>>().join(" ")))
                    .collect::<Vec<_>>()
                    .join(";"),
            ),
        ),
        (
            "avar2",
            text(&project.avar2.as_ref().map_or(String::new(), |v| {
                let axes: Vec<String> = v.axes.iter().map(|(t, min, def, max)| format!("{},{},{},{}", t, min, def, max)).collect();
                format!("{};{}", axes.join(";"), crate::color_fonts::hex(&v.table))
            })),
        ),
        ("glyphs", J::Arr(project.glyphs.values().map(glyph_json).collect())),
    ]);
    let mut out = String::with_capacity(project.glyphs.len() * 2048 + 4096);
    write_json(&mut out, &root, 0, false);
    out.push('\n');
    out
}

/// Save `project` to `path` in the native `.gforge` format and return the bytes written.
///
/// The write is atomic: the text goes to a temporary file in the same directory, is synced
/// to disk and then renamed over `path`, so a crash never leaves a half-written project.
pub fn save_project(project: &FontProject, path: &Path) -> Result<usize, String> {
    save_text(&project_to_string(project), path)
}

/// Write a text file: complete, or not at all.
pub(crate) fn save_text(text: &str, path: &Path) -> Result<usize, String> {
    crate::export::write_file(path, text.as_bytes())
}

// =============================================================================
// JSON -> Model
// =============================================================================

fn f(v: Option<&JsonVal>) -> Option<f32> {
    match v {
        Some(JsonVal::Num(n)) => Some(*n as f32),
        _ => None,
    }
}

fn get_f(v: &JsonVal, key: &str, default: f32) -> f32 {
    f(v.get(key)).unwrap_or(default)
}

fn get_usize(v: &JsonVal, key: &str) -> usize {
    f64_of(v.get(key)).map(|n| n.max(0.0) as usize).unwrap_or(0)
}

fn f64_of(v: Option<&JsonVal>) -> Option<f64> {
    match v {
        Some(JsonVal::Num(n)) => Some(*n),
        _ => None,
    }
}

fn get_bool(v: &JsonVal, key: &str, default: bool) -> bool {
    match v.get(key) {
        Some(JsonVal::Bool(b)) => *b,
        _ => default,
    }
}

fn get_str(v: &JsonVal, key: &str) -> String {
    v.get(key).and_then(|s| s.as_str()).unwrap_or("").to_string()
}

fn get_opt_str(v: &JsonVal, key: &str) -> Option<String> {
    match v.get(key) {
        Some(JsonVal::Str(s)) => Some(s.clone()),
        _ => None,
    }
}

fn get_arr<'a>(v: &'a JsonVal, key: &str) -> &'a [JsonVal] {
    v.get(key).and_then(|a| a.as_arr()).unwrap_or(&[])
}

fn pt_of(v: Option<&JsonVal>) -> Option<Pt> {
    let a = v?.as_arr()?;
    Some(Pt::new(f(a.first())?, f(a.get(1))?))
}

fn rgba_of(v: Option<&JsonVal>) -> Option<[u8; 4]> {
    let a = v?.as_arr()?;
    let mut out = [0u8; 4];
    for (i, slot) in out.iter_mut().enumerate() {
        *slot = f64_of(a.get(i))?.clamp(0.0, 255.0) as u8;
    }
    Some(out)
}

fn node_of(v: &JsonVal) -> Result<Node, String> {
    let a = v.as_arr().ok_or("node is not an array")?;
    let (Some(x), Some(y)) = (f(a.first()), f(a.get(1))) else {
        return Err("node without coordinates".into());
    };
    let kind = match a.get(2).and_then(|k| k.as_str()) {
        Some("c") => NodeKind::Corner,
        Some("s") => NodeKind::Smooth,
        Some("g") => NodeKind::Genius,
        Some("o") => NodeKind::OffCurveCubic,
        Some("q") => NodeKind::OffCurveQuad,
        other => return Err(format!("unknown node kind {:?}", other)),
    };
    Ok(Node {
        pt: Pt::new(x, y),
        kind,
        name: match a.get(3) {
            Some(JsonVal::Str(s)) => Some(s.clone()),
            _ => None,
        },
        selected: matches!(a.get(4), Some(JsonVal::Bool(true))),
    })
}

fn filter_of(v: &JsonVal) -> Result<LiveFilter, String> {
    Ok(match get_str(v, "type").as_str() {
        "smart_corner" => LiveFilter::SmartCorner {
            radius: get_f(v, "radius", 0.0),
            g2_continuity: get_f(v, "g2_continuity", 0.0),
        },
        "ink_trap" => LiveFilter::InkTrap {
            depth: get_f(v, "depth", 0.0),
            width: get_f(v, "width", 0.0),
            max_angle_deg: get_f(v, "max_angle_deg", 0.0),
            smoothing: get_f(v, "smoothing", 0.0),
        },
        "power_brush" => LiveFilter::PowerBrush {
            thickness: get_f(v, "thickness", 0.0),
            angle_deg: get_f(v, "angle_deg", 0.0),
            contrast: get_f(v, "contrast", 0.0),
        },
        "skin" => LiveFilter::Skin {
            source_glyph: get_str(v, "source_glyph"),
            target_node_index: get_usize(v, "target_node_index"),
            adapt_orientation: get_bool(v, "adapt_orientation", false),
        },
        "live" => crate::effects::parse(&get_str(v, "def"))?,
        other => return Err(format!("unknown live filter `{}`", other)),
    })
}

fn element_of(v: &JsonVal) -> Result<Element, String> {
    let kind = match get_str(v, "kind").as_str() {
        "outline" => ElementKind::Outline,
        "component" => ElementKind::Component,
        "reference" => ElementKind::Reference,
        "power_brush_stroke" => ElementKind::PowerBrushStroke,
        "live_filter" => ElementKind::LiveFilter,
        "skin_element" => ElementKind::SkinElement,
        other => return Err(format!("unknown element kind `{}`", other)),
    };
    let mut contours = Vec::new();
    for c in get_arr(v, "contours") {
        let mut nodes = Vec::new();
        for n in get_arr(c, "nodes") {
            nodes.push(node_of(n)?);
        }
        contours.push(Contour::new(nodes, get_bool(c, "closed", true)));
    }
    let mut filters = Vec::new();
    for fl in get_arr(v, "filters") {
        filters.push(filter_of(fl)?);
    }
    Ok(Element {
        name: get_str(v, "name"),
        kind,
        contours,
        component_ref: get_opt_str(v, "component_ref"),
        offset: pt_of(v.get("offset")).unwrap_or(Pt::new(0.0, 0.0)),
        scale: pt_of(v.get("scale")).unwrap_or(Pt::new(1.0, 1.0)),
        location: location_of(&get_str(v, "location")),
        balls: crate::metaball::from_text(&get_str(v, "balls")),
        filters,
        visible: get_bool(v, "visible", true),
        locked: get_bool(v, "locked", false),
        free: get_bool(v, "free", false),
    })
}

fn elements_of(v: &JsonVal) -> Result<Vec<Element>, String> {
    get_arr(v, "elements").iter().map(element_of).collect()
}

fn guide_of(v: &JsonVal) -> Result<Guide, String> {
    Ok(Guide {
        name: get_str(v, "name"),
        tag: get_opt_str(v, "tag"),
        origin: pt_of(v.get("origin")).unwrap_or(Pt::new(0.0, 0.0)),
        angle_deg: get_f(v, "angle_deg", 0.0),
        orientation: match get_str(v, "orientation").as_str() {
            "horizontal" => GuideOrientation::Horizontal,
            "vertical" => GuideOrientation::Vertical,
            "diagonal" => GuideOrientation::Diagonal,
            other => return Err(format!("unknown guide orientation `{}`", other)),
        },
        is_font_guide: get_bool(v, "is_font_guide", false),
        locked: get_bool(v, "locked", false),
        master: get_opt_str(v, "master"),
        source: get_str(v, "source"),
    })
}

fn layer_of(v: &JsonVal) -> Result<(String, GlyphLayer), String> {
    let key = get_str(v, "key");
    let mut layer = GlyphLayer::new(
        get_opt_str(v, "master_name").unwrap_or_else(|| key.clone()),
        get_f(v, "advance_width", 0.0),
        elements_of(v)?,
    );
    layer.vertical = get_str(v, "vertical").split_once(' ').and_then(|(h, o)| Some((h.parse().ok()?, o.parse().ok()?)));
    for a in get_arr(v, "anchors") {
        layer.anchors.push(Anchor {
            name: get_str(a, "name"),
            pt: pt_of(a.get("pt")).ok_or("anchor without a point")?,
        });
    }
    for g in get_arr(v, "guides") {
        layer.guides.push(guide_of(g)?);
    }
    for h in get_arr(v, "hints") {
        layer.hints.push(Hint {
            is_vertical: get_bool(h, "is_vertical", false),
            position: get_f(h, "position", 0.0),
            width: get_f(h, "width", 0.0),
        });
    }
    for c in get_arr(v, "color_layers") {
        layer.color_layers.push(ColorLayer {
            name: get_str(c, "name"),
            palette_index: get_usize(c, "palette_index"),
            rgba: rgba_of(c.get("rgba")).unwrap_or([0, 0, 0, 255]),
            element_indices: get_arr(c, "element_indices")
                .iter()
                .filter_map(|i| f64_of(Some(i)).map(|n| n as usize))
                .collect(),
        });
    }
    for s in get_arr(v, "sigma_trajectories") {
        layer.sigma_trajectories.push(SigmaTrajectory {
            contour_idx: get_usize(s, "contour_idx"),
            node_idx: get_usize(s, "node_idx"),
            ctrl1_delta: pt_of(s.get("ctrl1_delta")).unwrap_or(Pt::new(0.0, 0.0)),
            ctrl2_delta: pt_of(s.get("ctrl2_delta")),
        });
    }
    for b in get_arr(v, "bracket_layers") {
        layer.bracket_layers.push(BracketLayer {
            name: get_str(b, "name"),
            axis_tag: get_str(b, "axis_tag"),
            min_value: get_f(b, "min_value", 0.0),
            max_value: get_f(b, "max_value", 0.0),
            more: get_arr(b, "more").iter().filter_map(|r| r.as_arr()).filter_map(|r| Some((r.first()?.as_str()?.to_string(), f(r.get(1))?, f(r.get(2))?))).collect(),
            elements: elements_of(b)?,
            advance_width: get_f(b, "advance_width", 0.0),
        });
    }
    for s in get_arr(v, "sketch") {
        let nodes = get_arr(s, "nodes").iter().map(node_of).collect::<Result<Vec<_>, _>>()?;
        layer.sketch.push(Stroke { line: Contour::new(nodes, get_bool(s, "closed", false)), width: get_f(s, "width", 0.0) });
    }
    for fl in get_arr(v, "filters") {
        layer.filters.push(filter_of(fl)?);
    }
    Ok((key, layer))
}

fn metrics_of(v: Option<&JsonVal>) -> FontMetrics {
    let d = FontMetrics::default();
    let Some(v) = v else { return d };
    FontMetrics {
        upm: get_f(v, "upm", d.upm),
        ascender: get_f(v, "ascender", d.ascender),
        descender: get_f(v, "descender", d.descender),
        cap_height: get_f(v, "cap_height", d.cap_height),
        x_height: get_f(v, "x_height", d.x_height),
        italic_angle: get_f(v, "italic_angle", d.italic_angle),
        typo_ascender: get_f(v, "typo_ascender", d.typo_ascender),
        typo_descender: get_f(v, "typo_descender", d.typo_descender),
        typo_line_gap: get_f(v, "typo_line_gap", d.typo_line_gap),
        hhea_ascender: f(v.get("hhea_ascender")),
        hhea_descender: f(v.get("hhea_descender")),
        hhea_line_gap: f(v.get("hhea_line_gap")),
        win_ascent: f(v.get("win_ascent")),
        win_descent: f(v.get("win_descent")),
    }
}

/// Parse `.gforge` JSON text into a project (undo / redo stacks start empty).
pub fn project_from_str(src: &str) -> Result<FontProject, String> {
    let root = JsonParser::new(src)
        .parse_val()
        .map_err(|e| format!("not a GlyphForge project (invalid JSON: {})", e))?;
    if root.get("format").and_then(|v| v.as_str()) != Some(FORMAT_NAME) {
        return Err("not a GlyphForge project file (missing `\"format\": \"glyphforge-project\"`)".into());
    }
    let file_version = f64_of(root.get("format_version")).unwrap_or(0.0) as u32;
    if file_version > FORMAT_VERSION {
        return Err(format!(
            "project file format {} is newer than this GlyphForge build understands ({})",
            file_version, FORMAT_VERSION
        ));
    }

    let mut project = FontProject::new(get_str(&root, "family_name"));
    project.designer = get_str(&root, "designer");
    project.version = get_str(&root, "version");
    project.info = root.get("info").map_or_else(FontInfo::default, info_of);

    project.axes = get_arr(&root, "axes")
        .iter()
        .map(|a| DesignAxis {
            tag: get_str(a, "tag"),
            name: get_str(a, "name"),
            min: get_f(a, "min", 0.0),
            default: get_f(a, "default", 0.0),
            max: get_f(a, "max", 0.0),
        })
        .collect();

    project.masters = get_arr(&root, "masters")
        .iter()
        .map(|m| {
            let mut location = BTreeMap::new();
            for entry in get_arr(m, "location") {
                if let Some([JsonVal::Str(tag), JsonVal::Num(v)]) = entry.as_arr() {
                    location.insert(tag.clone(), *v as f32);
                }
            }
            MasterDef { name: get_str(m, "name"), location, metrics: metrics_of(m.get("metrics")), partial: matches!(m.get("partial"), Some(JsonVal::Bool(true))) }
        })
        .collect();

    project.font_guides.clear();
    for g in get_arr(&root, "font_guides") {
        project.font_guides.push(guide_of(g)?);
    }

    if let Some(classes) = root.get("kerning_classes").and_then(|v| v.as_obj()) {
        for (name, members) in classes {
            let members = members
                .as_arr()
                .unwrap_or(&[])
                .iter()
                .filter_map(|m| m.as_str().map(|s| s.to_string()))
                .collect();
            project.kerning_classes.insert(name.clone(), members);
        }
    }
    for pair in get_arr(&root, "kerning_pairs") {
        if let Some([JsonVal::Str(l), JsonVal::Str(r), JsonVal::Num(v)]) = pair.as_arr() {
            project.kerning_pairs.insert((l.clone(), r.clone()), v.round() as i32);
        } else {
            return Err("malformed kerning pair (expected [left, right, value])".into());
        }
    }
    for row in get_arr(&root, "master_kerning") {
        if let Some([JsonVal::Str(m), JsonVal::Str(l), JsonVal::Str(r), JsonVal::Num(v)]) = row.as_arr() {
            project.master_kerning.entry(m.clone()).or_default().insert((l.clone(), r.clone()), v.round() as i32);
        }
    }
    project.opentype_fea = get_str(&root, "opentype_fea");
    project.layout = crate::gsub::layout_from_text(&get_str(&root, "layout"));
    project.glyph_order = get_str(&root, "glyph_order").lines().map(|s| s.to_string()).collect();
    project.hinting = crate::hints::from_text(&get_str(&root, "hinting"));
    project.instructions = crate::tt_code::from_text(&get_str(&root, "instructions"));
    project.color = crate::color_fonts::from_text(&get_str(&root, "color"));
    project.filters = crate::filters::from_text(&get_str(&root, "filters"));
    project.profiles = crate::export::from_text(&get_str(&root, "profiles"), &mut project.notes);
    if let Some((a, b)) = get_str(&root, "underline").split_once(' ') {
        if let (Ok(a), Ok(b)) = (a.parse(), b.parse()) {
            project.underline = Some((a, b));
        }
    }
    if let [Ok(a), Ok(b), Ok(c)] = get_str(&root, "vhea").split(' ').map(str::parse).collect::<Vec<_>>()[..] {
        project.vhea = Some((a, b, c));
    }
    project.stat = crate::stat::from_text(&get_str(&root, "stat"));
    for line in get_str(&root, "instances").lines() {
        if let Some((n, loc)) = line.split_once('\t') {
            let loc = loc.split(' ').filter_map(|p| p.split_once('=')).filter_map(|(t, v)| Some((t.to_string(), v.parse().ok()?))).collect();
            project.instances.push((n.to_string(), loc));
        }
    }
    for entry in get_str(&root, "axis_maps").split(';') {
        if let Some((tag, pairs)) = entry.split_once(':') {
            let map: Vec<(f32, f32)> = pairs
                .split(' ')
                .filter_map(|p| p.split_once(','))
                .filter_map(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?)))
                .collect();
            if !map.is_empty() {
                project.axis_maps.insert(tag.to_string(), map);
            }
        }
    }

    if let Some((axes, table)) = get_str(&root, "avar2").rsplit_once(';') {
        let axis = |a: &str| {
            let v: Vec<&str> = a.rsplitn(4, ',').collect();
            Some((v.get(3)?.to_string(), v[2].parse().ok()?, v[1].parse().ok()?, v[0].parse().ok()?))
        };
        let axes: Option<Vec<_>> = axes.split(';').map(axis).collect();
        project.avar2 = axes.and_then(|axes| crate::gvar_import::Avar2 { axes, table: crate::color_fonts::unhex(table) }.checked());
    }

    for gv in get_arr(&root, "glyphs") {
        let name = get_str(gv, "name");
        let mut glyph = Glyph::new(name.clone(), f64_of(gv.get("unicode")).map(|u| u as u32));
        glyph.instructions = crate::tt_code::glyph_from_text(&get_str(gv, "instructions")).map(Box::new);
        glyph.tt_commands = crate::tt_commands::Commands::from_text(&get_str(gv, "tt_commands"));
        glyph.extra_unicodes = get_arr(gv, "extra_unicodes")
            .iter()
            .filter_map(|u| f64_of(Some(u)).map(|n| n as u32))
            .collect();
        glyph.vertical = get_str(gv, "vertical").split_once(' ').and_then(|(h, o)| Some((h.parse().ok()?, o.parse().ok()?)));
        glyph.left_kern_class = get_opt_str(gv, "left_kern_class");
        glyph.right_kern_class = get_opt_str(gv, "right_kern_class");
        glyph.mark_color = rgba_of(gv.get("mark_color"));
        glyph.background = gv.get("background").and_then(background_of);
        glyph.links = crate::links::Links::from_text(&get_str(gv, "links"));
        glyph.smart = crate::smart::Smart::from_text(&get_str(gv, "smart"));
        glyph.meta.source_name = get_str(gv, "source_name");
        glyph.meta.production = get_str(gv, "production");
        glyph.meta.skip_export = matches!(gv.get("skip_export"), Some(JsonVal::Bool(true)));
        glyph.tags = get_arr(gv, "tags").iter().filter_map(|t| t.as_str().map(String::from)).collect();
        for lv in get_arr(gv, "layers") {
            let (key, layer) =
                layer_of(lv).map_err(|e| format!("glyph `{}`: {}", name, e))?;
            glyph.layers.insert(key, layer);
        }
        for sv in get_arr(gv, "snapshots") {
            let (sname, layer) =
                layer_of(sv).map_err(|e| format!("glyph `{}` snapshot: {}", name, e))?;
            glyph.snapshots.push(crate::model::SnapshotLayer { name: sname, layer });
        }
        if let Some(pv) = gv.get("proposal").filter(|v| v.get("layers").is_some()) {
            glyph.proposal = Some(Box::new(proposal_of(pv).map_err(|e| format!("glyph `{}`: {}", name, e))?));
        }
        project.glyphs.insert(name, glyph);
    }
    crate::guides::adopt_kept(&mut project);
    Ok(project)
}

/// Load a native `.gforge` project file written by [`save_project`].
pub fn load_project(path: &Path) -> Result<FontProject, String> {
    let src = fs::read_to_string(path)
        .map_err(|e| format!("load_project: cannot read `{}`: {}", path.display(), e))?;
    project_from_str(&src).map_err(|e| format!("load_project: `{}`: {}", path.display(), e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ttf_compiler::compile_static_ttf;

    fn scratch(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("glyphforge-{}-{}", std::process::id(), name))
    }

    /// Field-by-field comparison (clearer failures than one giant `assert_eq!`).
    fn assert_same(a: &FontProject, b: &FontProject) {
        assert_eq!(a.family_name, b.family_name);
        assert_eq!(a.designer, b.designer);
        assert_eq!(a.version, b.version);
        assert_eq!(a.axes, b.axes);
        assert_eq!(a.masters, b.masters);
        assert_eq!(a.font_guides, b.font_guides);
        assert_eq!(a.kerning_pairs, b.kerning_pairs);
        assert_eq!(a.kerning_classes, b.kerning_classes);
        assert_eq!(a.opentype_fea, b.opentype_fea);
        assert_eq!(
            a.glyphs.keys().collect::<Vec<_>>(),
            b.glyphs.keys().collect::<Vec<_>>()
        );
        for (name, ga) in &a.glyphs {
            assert_eq!(ga, &b.glyphs[name], "glyph `{}` differs", name);
        }
    }

    /// The demo project with every optional corner of the model filled in.
    fn rich_project() -> FontProject {
        let mut p = crate::opentype::seed_demo_project();
        p.designer = "Zoë \"Quote\" \\ Backslash\tTab".into();
        p.version = "2.345".into();
        p.kerning_pairs.insert(("A".into(), "O".into()), -37);
        p.kerning_pairs.insert(("@L_O".into(), "dollar".into()), 12);
        p.kerning_classes.insert("R_round".into(), vec!["O".into(), "dollar".into()]);
        p.opentype_fea = "languagesystem taml dflt;\nfeature liga {\n\tsub A O by dollar; # \"அ\" \u{1F600}\n} liga;\n".into();
        p.masters[0].metrics.hhea_ascender = Some(1980.5);
        p.masters[0].metrics.win_descent = Some(860.0);
        p.masters[0].metrics.typo_line_gap = 328.0;
        p.masters[1].metrics.italic_angle = -9.25;
        p.masters[2].location.insert("wdth".into(), 112.5);
        p.font_guides.push(Guide {
            name: "Slant".into(),
            tag: None,
            origin: Pt::new(12.25, -3.5),
            angle_deg: 77.7,
            orientation: GuideOrientation::Diagonal,
            is_font_guide: true,
            locked: false,
            master: Some("Black".into()),
            source: "<guideline x='1'/>".into(),
        });

        let a = p.glyphs.get_mut("A").unwrap();
        a.mark_color = Some([255, 128, 0, 200]);
        a.background = Some(crate::model::Background { width: 5, height: 40, ink: std::sync::Arc::new((0..200).collect()), left: -3.5, bottom: 0.0, top: 700.0 });
        a.extra_unicodes = vec![0x0391, 0x0410];
        let reg = a.layers.get_mut("Regular").unwrap();
        reg.anchors.push(Anchor { name: "ogonek".into(), pt: Pt::new(1011.125, -0.333) });
        reg.guides.push(Guide {
            name: "stem".into(),
            tag: Some("local".into()),
            origin: Pt::new(400.0, 0.0),
            angle_deg: 90.0,
            orientation: GuideOrientation::Vertical,
            is_font_guide: false,
            locked: true,
            master: Some("Black".into()),
            source: "<guideline x='1'/>".into(),
        });
        reg.hints.push(Hint { is_vertical: true, position: 110.0, width: 168.0 });
        reg.hints.push(Hint { is_vertical: false, position: 0.0, width: -21.0 });
        reg.color_layers.push(ColorLayer {
            name: "ink".into(),
            palette_index: 3,
            rgba: [1, 2, 3, 4],
            element_indices: vec![0, 2],
        });
        reg.sigma_trajectories.push(SigmaTrajectory {
            contour_idx: 0,
            node_idx: 5,
            ctrl1_delta: Pt::new(-4.5, 9.0),
            ctrl2_delta: Some(Pt::new(0.1, -0.2)),
        });
        // Node name / selection, an open contour with quadratic and cubic off-curves.
        reg.elements[0].contours[0].nodes[1].name = Some("apex".into());
        reg.elements[0].contours[0].nodes[2].selected = true;
        let mut open = Element::outline(
            "open sketch",
            vec![Contour::new(
                vec![
                    Node::on(0.1, 0.2, NodeKind::Corner),
                    Node::off_quad(10.0, 33.333),
                    Node::on(20.0, 0.0, NodeKind::Smooth),
                    Node::off_cubic(30.0, 1e-3),
                    Node::off_cubic(40.0, -1234567.9),
                    Node::on(50.0, 0.0, NodeKind::Genius),
                ],
                false,
            )],
        );
        open.kind = ElementKind::PowerBrushStroke;
        open.visible = false;
        open.locked = true;
        open.filters.push(LiveFilter::PowerBrush { thickness: 40.0, angle_deg: 30.0, contrast: 0.5 });
        open.filters.push(LiveFilter::Skin {
            source_glyph: "dollar".into(),
            target_node_index: 2,
            adapt_orientation: true,
        });
        reg.elements.push(open);
        // A component element with target, offset and scale.
        let mut comp = Element::component("O ref", "O", Pt::new(120.0, -45.5));
        comp.scale = Pt::new(0.5, -1.25);
        reg.elements.push(comp);
        let mut reference = Element::component("ref", "dollar", Pt::new(0.0, 0.0));
        reference.kind = ElementKind::Reference;
        reg.elements.push(reference);
        let mut skin = Element::outline("skin", Vec::new());
        skin.kind = ElementKind::SkinElement;
        reg.elements.push(skin);

        // A layer whose map key differs from its master name, and an empty glyph.
        let mut odd = GlyphLayer::new("Regular", 512.0, Vec::new());
        odd.bracket_layers.push(BracketLayer {
            name: "alt".into(),
            axis_tag: "wdth".into(),
            min_value: 75.0,
            max_value: 90.0,
            more: vec![("wght".into(), 600.0, 900.0), ("opsz".into(), 8.0, 12.5)],
            elements: vec![Element::outline("b", vec![Contour::rect(0.0, 0.0, 10.0, 10.0)])],
            advance_width: 444.0,
        });
        a.layers.insert("#mask".into(), odd);
        p.glyphs.insert("empty.alt".into(), Glyph::new("empty.alt", None));
        p
    }

    #[test]
    fn vertical_metrics_differ_between_weights() {
        let mut p = crate::opentype::seed_demo_project();
        let names = ["A".to_string()];
        crate::actions::run(&mut p, "vertical", "1600 1400", &names).unwrap();
        crate::actions::run(&mut p, "vertical", "1700 1450 Black", &names).unwrap();
        let dir = std::env::temp_dir().join(format!("gf-upright-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        save_project(&p, &dir.join("a.gforge")).unwrap();
        crate::glyphs_io::export_glyphs_file(&p, &dir.join("a.glyphs")).unwrap();
        crate::fontra_io::export_fontra(&p, &dir.join("a.fontra")).unwrap();
        for back in [load_project(&dir.join("a.gforge")).unwrap(), crate::formats_io::open_any(&dir.join("a.glyphs")).unwrap(), crate::fontra_io::import_fontra(&dir.join("a.fontra")).unwrap()] {
            let g = &back.glyphs["A"];
            assert_eq!((back.vertical_of(g, "Regular"), back.vertical_of(g, "Black")), ((1600.0, 1400.0), (1700.0, 1450.0)));
        }
        std::fs::remove_dir_all(&dir).unwrap();
        let font = crate::ttf_compiler::try_compile_variable_ttf(&p).unwrap();
        assert!([b"vhea", b"vmtx", b"VVAR"].iter().all(|t| font.windows(4).any(|w| w == *t)));
    }

    #[test]
    fn a_proposal_waits_is_saved_and_is_accepted_or_refused() {
        let mut p = crate::opentype::seed_demo_project();
        let before = p.glyphs["A"].layers.clone();
        let report = crate::codemode::execute_script(&mut p, "start_proposal(); draw(\"A\", \"M 100 0 L 300 700\", \"80\"); propose(\"a single stroke\")");
        assert!(report.ok, "{:?}", report.error);
        assert_eq!(p.glyphs["A"].layers, before);
        let file = std::env::temp_dir().join(format!("gf-proposal-{}.gforge", std::process::id()));
        save_project(&p, &file).unwrap();
        let mut back = load_project(&file).unwrap();
        std::fs::remove_file(&file).unwrap();
        let offer = back.glyphs["A"].proposal.clone().unwrap();
        assert!(offer.note == "a single stroke" && offer.still_fits(&back.glyphs["A"].layers));
        let mut changed = back.clone();
        changed.glyphs.get_mut("A").unwrap().layers.values_mut().for_each(|l| l.advance_width += 10.0);
        assert!(crate::actions::run(&mut changed, "accept_proposal", "", &["A".into()]).unwrap_err().contains("changed since"));
        crate::actions::run(&mut back, "accept_proposal", "", &["A".into()]).unwrap();
        assert_eq!(back.glyphs["A"].layers, offer.layers);
        assert!(back.glyphs["A"].proposal.is_none());
    }

    #[test]
    fn waiting_proposals_are_stepped_through_in_order() {
        let mut p = crate::opentype::seed_demo_project();
        let run = |p: &mut FontProject, s: &str| crate::codemode::execute_script(p, s);
        assert!(run(&mut p, "next_proposal()").error.unwrap().contains("none is waiting"));
        let names: Vec<String> = p.glyphs.keys().take(3).cloned().collect();
        for (n, note) in [(&names[0], "first"), (&names[2], "last")] {
            assert!(run(&mut p, &format!("start_proposal(); draw(\"{n}\", \"M 100 0 L 300 700\", \"80\"); propose(\"{note}\")")).ok);
        }
        // From the glyph between: forward, around the end, back, and accepting the selected one.
        let steps = "next_proposal(); next_proposal(); action(\"previous_proposal\"); action(\"accept_proposal\"); next_proposal(); next_proposal()";
        let r = run(&mut p, &format!("select(\"{}\"); {steps}", names[1]));
        assert!(r.ok, "{:?}", r.error);
        let said: Vec<&String> = r.logs.iter().filter(|l| l.starts_with("Proposal ")).collect();
        let (a, c) = (format!("{}: first", names[0]), format!("{}: last", names[2]));
        assert_eq!(said, [&format!("Proposal 2 of 2: {c}"), &format!("Proposal 1 of 2: {a}"), &format!("Proposal 2 of 2: {c}"), &format!("Proposal 1 of 1: {a}"), &format!("Proposal 1 of 1: {a}")]);
        assert!(p.glyphs[&names[2]].proposal.is_none() && p.glyphs[&names[0]].proposal.is_some());
        // A second proposal for the same glyph says that it takes the place of the first.
        let r = run(&mut p, &format!("start_proposal(); draw(\"{}\", \"M 100 0 L 300 600\", \"90\"); propose(\"again\")", names[0]));
        assert!(r.logs.iter().any(|l| l.contains("replaces") && l.contains("first")), "{:?}", r.logs);
        // The app goes to the glyph and leaves no undo step.
        let mut app = crate::studio_ui::GlyphForgeApp::new();
        (app.project, app.active_glyph) = (p, names[1].clone());
        let undo = app.project.undo_stack.len();
        app.run_quick("next_proposal");
        assert_eq!((&app.active_glyph, app.project.undo_stack.len()), (&names[0], undo), "{}", app.status_hint);
        assert_eq!(app.tab, crate::studio_ui::WorkspaceTab::GlyphStudio);
    }

    #[test]
    fn vertical_metrics_survive_saving_and_exporting() {
        let mut p = crate::opentype::seed_demo_project();
        let master = p.default_master_name();
        crate::actions::run(&mut p, "vertical", "1000 880", &["A".into()]).unwrap();
        let want = Some((1000.0, 880.0));
        let dir = std::env::temp_dir().join(format!("gf-vertical-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        save_project(&p, &dir.join("a.gforge")).unwrap();
        assert_eq!(load_project(&dir.join("a.gforge")).unwrap().glyphs["A"].vertical, want);
        for font in [compile_static_ttf(&p, &master), crate::otf_cff::compile_static_otf(&p, &master)] {
            let back = crate::importers::import_ttf_bytes(&font).unwrap();
            assert_eq!(back.glyphs["A"].vertical, want);
        }
        crate::formats_io::export_ufo_v3(&p, &master, &dir.join("a.ufo")).unwrap();
        assert_eq!(crate::formats_io::import_ufo_v3(&dir.join("a.ufo")).unwrap().glyphs["A"].vertical, want);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn vertical_line_metrics_are_kept_in_every_format() {
        let mut p = crate::opentype::seed_demo_project();
        let master = p.default_master_name();
        // Set for the font alone, they are enough for vertical tables.
        crate::actions::run(&mut p, "vertical_line", "620 -380 90", &[]).unwrap();
        let want = Some((620.0, -380.0, 90.0));
        let variable = crate::ttf_compiler::compile_variable_ttf(&p);
        for font in [compile_static_ttf(&p, &master), crate::otf_cff::compile_static_otf(&p, &master), variable] {
            assert_eq!(crate::importers::import_ttf_bytes(&font).unwrap().vhea, want);
        }
        let dir = std::env::temp_dir().join(format!("gf-vhea-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        save_project(&p, &dir.join("a.gforge")).unwrap();
        assert_eq!(load_project(&dir.join("a.gforge")).unwrap().vhea, want);
        for name in ["a.ufo", "a.designspace", "a.glyphs", "a.glyphspackage", "a.fontra"] {
            crate::formats_io::save_source(&p, &master, &dir.join(name)).unwrap();
            assert_eq!(crate::formats_io::open_any(&dir.join(name)).unwrap().vhea, want, "{name}");
        }
        std::fs::remove_dir_all(&dir).unwrap();

        // They grow with the em, and `auto` is half of it to each side.
        let upm = p.masters[0].metrics.upm;
        crate::actions::run(&mut p, "upm", &format!("{}", upm * 2.0), &[]).unwrap();
        assert_eq!(p.vhea, Some((1240.0, -760.0, 180.0)));
        crate::actions::run(&mut p, "vertical_line", "auto", &[]).unwrap();
        assert!(!p.has_vertical());
        crate::actions::run(&mut p, "vertical", "1000 880", &["A".into()]).unwrap();
        let back = crate::importers::import_ttf_bytes(&compile_static_ttf(&p, &master)).unwrap();
        assert_eq!(back.vhea, Some((upm, -upm, 0.0)));
    }

    #[test]
    fn project_round_trips_every_field() {
        let p = rich_project();
        let path = scratch("rich.gforge");
        let bytes = save_project(&p, &path).expect("save");
        assert_eq!(bytes as u64, fs::metadata(&path).unwrap().len());
        let loaded = load_project(&path).expect("load");
        assert_same(&p, &loaded);
        assert_eq!(p, loaded, "whole-project equality");
        // Saving the loaded project again gives the same text: the format is stable.
        assert_eq!(project_to_string(&p), project_to_string(&loaded));
        // The plain demo project too.
        let demo = crate::opentype::seed_demo_project();
        assert_eq!(project_from_str(&project_to_string(&demo)).unwrap(), demo);
        // And both compile to the same font bytes.
        assert_eq!(compile_static_ttf(&p, "Regular"), compile_static_ttf(&loaded, "Regular"));
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn save_is_atomic_and_load_rejects_foreign_files() {
        let p = crate::opentype::seed_demo_project();
        let path = scratch("atomic.gforge");
        save_project(&p, &path).expect("first save");
        // Overwriting an existing file works and leaves no temp file behind.
        let mut p2 = p.clone();
        p2.family_name = "Second".into();
        save_project(&p2, &path).expect("overwrite");
        assert_eq!(load_project(&path).unwrap().family_name, "Second");
        let leftovers: Vec<_> = fs::read_dir(path.parent().unwrap())
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().contains("atomic.gforge.") && e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "temp files left: {:?}", leftovers);
        // A failed save (target directory is a file) reports an error and keeps the old file.
        let bad = path.join("nested").join("x.gforge");
        assert!(save_project(&p, &bad).is_err());
        assert_eq!(load_project(&path).unwrap().family_name, "Second");

        assert!(project_from_str("{\"font\": {}}").unwrap_err().contains("not a GlyphForge project"));
        assert!(project_from_str("not json").is_err());
        let newer = project_to_string(&p).replace("\"format_version\": 1", "\"format_version\": 99");
        assert!(project_from_str(&newer).unwrap_err().contains("newer"));
        assert!(load_project(&scratch("missing.gforge")).is_err());
        let _ = fs::remove_file(&path);
    }

    /// A large FontLab source, named by `GLYPHFORGE_TEST_VFJ`; without it the test is skipped
    /// (with a note).
    #[test]
    fn large_vfj_import_survives_save_and_load() {
        let Ok(vfj_path) = std::env::var("GLYPHFORGE_TEST_VFJ") else {
            eprintln!("skipped: GLYPHFORGE_TEST_VFJ is not set");
            return;
        };
        let Ok(src) = fs::read_to_string(&vfj_path) else {
            eprintln!("skipped: {} not found", vfj_path);
            return;
        };
        let p = crate::importers::import_vfj_json(&src).expect("import vfj");
        assert!(p.glyphs.len() > 100);
        assert!(!p.kerning_pairs.is_empty() && !p.kerning_classes.is_empty());
        assert!(!p.opentype_fea.is_empty());

        let path = scratch("large.gforge");
        save_project(&p, &path).expect("save");
        let loaded = load_project(&path).expect("load");
        assert_eq!(loaded.glyphs.len(), p.glyphs.len());
        assert_eq!(loaded.kerning_pairs.len(), p.kerning_pairs.len());
        assert_eq!(loaded.kerning_classes.len(), p.kerning_classes.len());
        assert_same(&p, &loaded);
        let master = p.default_master_name();
        let before = compile_static_ttf(&p, &master);
        let after = compile_static_ttf(&loaded, &master);
        assert!(before == after, "exported TTF bytes differ after save + load");
        let _ = fs::remove_file(&path);
    }
}
