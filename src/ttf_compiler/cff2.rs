//! **`CFF2`**: cubic outlines that vary, for a variable `.otf`.
//!
//! Every number of a glyph is a [`Val`]: its value in the default master and one delta per
//! region. Deltas are worked out on absolute points and only then made relative, so rounding
//! never adds up along an outline. Stem hints follow the points they were measured on, and the
//! alignment zones vary when every master has the same ones.

use super::*;
use crate::otf_cff::{blue_scale, hint_masks, push_dict_int, push_dict_real, push_t2_int, std_vertical, CubicOp};
use crate::tt_hinter::{FontHints, HintGlyph};

/// Numbers one operator may leave on the stack of a `CFF2` interpreter.
const STACK: usize = 513;
/// Longest run of arguments for one drawing operator, well inside [`STACK`].
const MAX_ARGS: usize = 192;

/// The default value, then the delta of each region.
type Val = Vec<i32>;

fn minus(a: &Val, b: &Val) -> Val {
    a.iter().zip(b).map(|(a, b)| a - b).collect()
}

fn is_zero(v: &Val) -> bool {
    v.iter().all(|d| *d == 0)
}

/// Value of `v` where each region applies by the given share.
fn value_at(v: &Val, shares: &[f32]) -> f32 {
    v[0] as f32 + v[1..].iter().zip(shares).map(|(d, s)| *d as f32 * s).sum::<f32>()
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Seg {
    Move,
    Line,
    Curve,
}

/// Closed contours as moves, lines and cubic curves, with whole-numbered absolute points.
/// Nothing is left out, so masters that match give the same steps.
fn cubic_path(layer: &GlyphLayer) -> (Vec<Seg>, Vec<(f32, f32)>) {
    let (mut segs, mut pts) = (Vec::new(), Vec::new());
    let max = crate::checks::MAX_COORD_CFF2;
    let whole = |p: Pt| Pt::new(p.x.round().clamp(-max, max), p.y.round().clamp(-max, max));
    for c in layer.all_contours().into_iter().filter(|c| c.closed && c.nodes.len() >= 2) {
        let n = c.nodes.len();
        let Some(start) = c.nodes.iter().position(|nd| nd.is_on_curve()) else { continue };
        let node = |i: usize| &c.nodes[(start + i) % n];
        let mut add = |seg: Seg, list: &[Pt]| {
            segs.push(seg);
            pts.extend(list.iter().map(|p| (whole(*p).x, whole(*p).y)));
        };
        add(Seg::Move, &[node(0).pt]);
        let mut i = 0;
        while i < n {
            let p0 = whole(node(i).pt);
            match node(i + 1).kind {
                NodeKind::OffCurveQuad => {
                    let (q, p) = (node(i + 1).pt, node(i + 2).pt);
                    // The same curve, one degree higher.
                    add(Seg::Curve, &[p0.lerp(q, 2.0 / 3.0), whole(p).lerp(q, 2.0 / 3.0), p]);
                    i += 2;
                }
                NodeKind::OffCurveCubic => {
                    add(Seg::Curve, &[node(i + 1).pt, node(i + 2).pt, node(i + 3).pt]);
                    i += 3;
                }
                _ => {
                    add(Seg::Line, &[node(i + 1).pt]);
                    i += 1;
                }
            }
        }
    }
    (segs, pts)
}

/// The box around the drawn curve, not around its control points.
fn tight_box(segs: &[Seg], pts: &[(f32, f32)]) -> Option<(i16, i16, i16, i16)> {
    let mut lo = (f32::INFINITY, f32::INFINITY);
    let mut hi = (f32::NEG_INFINITY, f32::NEG_INFINITY);
    let mut grow = |p: (f32, f32)| {
        lo = (lo.0.min(p.0), lo.1.min(p.1));
        hi = (hi.0.max(p.0), hi.1.max(p.1));
    };
    let mut at = 0;
    for s in segs {
        if *s != Seg::Curve {
            grow(pts[at]);
            at += 1;
            continue;
        }
        let p = [pts[at - 1], pts[at], pts[at + 1], pts[at + 2]];
        grow(p[3]);
        let one = |k: [f32; 4], t: f32| {
            let u = 1.0 - t;
            u * u * u * k[0] + 3.0 * u * u * t * k[1] + 3.0 * u * t * t * k[2] + t * t * t * k[3]
        };
        let (x, y) = (p.map(|q| q.0), p.map(|q| q.1));
        for k in [x, y] {
            // Where the derivative a t^2 + b t + c is zero.
            let a = k[3] - 3.0 * k[2] + 3.0 * k[1] - k[0];
            let b = 2.0 * (k[2] - 2.0 * k[1] + k[0]);
            let c = k[1] - k[0];
            let roots = if a.abs() < 1e-6 {
                [-c / b, f32::NAN]
            } else {
                let d = (b * b - 4.0 * a * c).sqrt();
                [(-b + d) / (2.0 * a), (-b - d) / (2.0 * a)]
            };
            roots.into_iter().filter(|t| *t > 0.0 && *t < 1.0).for_each(|t| grow((one(x, t), one(y, t))));
        }
        at += 3;
    }
    (lo.0 <= hi.0).then(|| (lo.0.floor() as i16, lo.1.floor() as i16, hi.0.ceil() as i16, hi.1.ceil() as i16))
}

/// One contour ready to write: its first point and its steps, without the empty ones.
struct Drawn {
    start: [Val; 2],
    steps: Vec<(Seg, Vec<[Val; 2]>)>,
}

/// Split into contours; steps that go nowhere in any master are dropped, and so is a last line
/// back to the start, which closing draws by itself.
fn contours(segs: &[Seg], pts: &[[Val; 2]]) -> Vec<Drawn> {
    let mut out: Vec<Drawn> = Vec::new();
    let mut at = 0;
    for s in segs {
        let n = if *s == Seg::Curve { 3 } else { 1 };
        let p = pts[at..at + n].to_vec();
        if *s == Seg::Move {
            out.push(Drawn { start: p[0].clone(), steps: Vec::new() });
        } else if p.iter().any(|q| *q != pts[at - 1]) {
            out.last_mut().expect("a move comes first").steps.push((*s, p));
        }
        at += n;
    }
    for c in &mut out {
        if c.steps.last().is_some_and(|(s, p)| *s == Seg::Line && p[0] == c.start) {
            c.steps.pop();
        }
    }
    out.retain(|c| !c.steps.is_empty());
    out
}

/// Numbers, blended where they vary, never deeper than [`STACK`].
fn push_vals(out: &mut Vec<u8>, vals: &[Val], push: fn(&mut Vec<u8>, i32), blend: u8) {
    let mut i = 0;
    while i < vals.len() {
        if vals[i][1..].iter().all(|d| *d == 0) {
            push(out, vals[i][0]);
            i += 1;
            continue;
        }
        let run = vals[i..].iter().take_while(|v| v[1..].iter().any(|d| *d != 0)).count();
        let n = run.min((STACK - 1 - i) / vals[i].len()).max(1);
        let group = &vals[i..i + n];
        group.iter().for_each(|v| push(out, v[0]));
        group.iter().flat_map(|v| &v[1..]).for_each(|d| push(out, *d));
        push(out, n as i32);
        out.push(blend);
        i += n;
    }
}

/// Add a drawing operator, joined with the one before it where the format allows that.
fn draw(cmds: &mut Vec<(u8, u8, Vec<Val>)>, op: u8, args: Vec<Val>) {
    // Operators that continue as each other: hlineto/vlineto and vhcurveto/hvcurveto.
    let partner = match op {
        6 => 7,
        7 => 6,
        30 => 31,
        31 => 30,
        5 | 8 | 26 | 27 => op,
        _ => 0,
    };
    if let Some((_, last, list)) = cmds.last_mut() {
        if *last == partner && list.len() + args.len() <= MAX_ARGS {
            *last = op;
            list.extend(args);
            return;
        }
    }
    cmds.push((op, op, args));
}

/// Stem hints of one direction: position and width, ascending.
type Stems = Vec<(Val, Val)>;

/// Tie each stem to the points it was measured on, so that it varies with them. `axis` is the
/// coordinate the stems cut, `peaks` the shares of the regions in each master. A stem that
/// turns over, or runs into another one, in some master is left out.
fn vary_stems(stems: &[(i16, i16)], contours: &[Drawn], axis: usize, peaks: &[Vec<f32>]) -> Stems {
    let ends: Vec<&Val> = contours.iter().flat_map(|c| std::iter::once(&c.start).chain(c.steps.iter().filter_map(|s| s.1.last()))).map(|p| &p[axis]).collect();
    let edge = |at: i32| -> Option<Val> {
        let near = ends.iter().map(|v| (v[0] - at).abs()).min().filter(|d| *d <= 2)?;
        let mut hits = ends.iter().filter(|v| (v[0] - at).abs() == near);
        let first = (*hits.next()?).clone();
        let same = |v: &Val| v[0] == first[0] && peaks.iter().all(|p| (value_at(v, p) - value_at(&first, p)).abs() <= 2.0);
        hits.all(|v| same(v)).then_some(first)
    };
    let moved = |v: &Val, by: i32| {
        let mut v = v.clone();
        v[0] += by;
        v
    };
    let span = |s: &(Val, Val), p: &[f32]| (value_at(&s.0, p), value_at(&s.1, p));
    let apart = |a: (f32, f32), b: (f32, f32)| a.0.max(a.0 + a.1) < b.0.min(b.0 + b.1);
    let rest = vec![0.0; peaks.first().map_or(0, |p| p.len())];
    let mut out: Stems = Vec::new();
    for &(pos, width) in stems {
        let (pos, width) = (pos as i32, width as i32);
        let fixed = |w: i32, like: &Val| like.iter().enumerate().map(|(i, _)| if i == 0 { w } else { 0 }).collect::<Val>();
        let stem = match width {
            // Hints for one edge: a bottom one is written 21 units above it.
            -21 => edge(pos - 21).map(|v| (moved(&v, 21), fixed(-21, &v))),
            -20 => edge(pos).map(|v| (v.clone(), fixed(-20, &v))),
            _ => edge(pos).zip(edge(pos + width)).map(|(a, b)| {
                let w = minus(&b, &a);
                (a, w)
            }),
        };
        let Some(stem) = stem else { continue };
        let upright = stem.1[0] < 0 || peaks.iter().chain([&rest]).all(|p| value_at(&stem.1, p) >= 1.0);
        // Stems that are apart in the default master must stay apart, in the same order.
        let clear = out.iter().all(|o| !apart(span(o, &rest), span(&stem, &rest)) || peaks.iter().all(|p| apart(span(o, p), span(&stem, p))));
        if upright && clear {
            out.push(stem);
        }
    }
    out.sort_by_key(|s| (s.0[0], s.1[0]));
    out
}

/// A piece of a charstring; one that draws a contour does not depend on where it is placed.
struct Piece {
    code: Vec<u8>,
    contour: bool,
}

/// A `CFF2` charstring: no width and no `endchar`.
fn charstring(set: usize, contours: &[Drawn], stems: &[Stems; 2], count: usize) -> Vec<Piece> {
    let mut pieces = Vec::new();
    let mut cs = Vec::new();
    if set > 0 {
        push_t2_int(&mut cs, set as i32);
        cs.push(15); // vsindex
    }
    let plain = stems.each_ref().map(|l| l.iter().map(|(p, w)| (p[0] as i16, w[0] as i16)).collect::<Vec<_>>());
    let masked = plain.iter().any(|l| crate::hints::any_overlap(l));
    for (list, op) in stems.iter().zip(if masked { [18, 23] } else { [1, 3] }) {
        let mut args: Vec<Val> = Vec::new();
        let mut edge = vec![0; count + 1];
        for (pos, width) in list {
            args.push(minus(pos, &edge));
            args.push(width.clone());
            edge = pos.iter().zip(width).map(|(a, b)| a + b).collect();
        }
        if !args.is_empty() {
            push_vals(&mut cs, &args, push_t2_int, 16);
            cs.push(op); // hstem, vstem, hstemhm, vstemhm
        }
    }
    let mut masks = if masked { hint_masks(&default_ops(contours), &(plain[0].clone(), plain[1].clone())) } else { Vec::new() }.into_iter();
    let mut mask_now = Vec::new();

    let mut pen = [vec![0; count + 1], vec![0; count + 1]];
    for c in contours {
        if let Some(m) = masks.next().filter(|m| *m != mask_now) {
            cs.push(19); // hintmask
            cs.extend(&m);
            mask_now = m;
        }
        let mut cmds: Vec<(u8, u8, Vec<Val>)> = Vec::new();
        let mut step = |to: &[Val; 2]| {
            let d = [minus(&to[0], &pen[0]), minus(&to[1], &pen[1])];
            pen = to.clone();
            d
        };
        let [dx, dy] = step(&c.start);
        match (is_zero(&dx), is_zero(&dy)) {
            (_, true) => draw(&mut cmds, 22, vec![dx]),       // hmoveto
            (true, _) => draw(&mut cmds, 4, vec![dy]),        // vmoveto
            _ => draw(&mut cmds, 21, vec![dx, dy]),           // rmoveto
        }
        for (seg, p) in &c.steps {
            if *seg == Seg::Line {
                let [dx, dy] = step(&p[0]);
                match (is_zero(&dx), is_zero(&dy)) {
                    (_, true) => draw(&mut cmds, 6, vec![dx]), // hlineto
                    (true, _) => draw(&mut cmds, 7, vec![dy]), // vlineto
                    _ => draw(&mut cmds, 5, vec![dx, dy]),     // rlineto
                }
                continue;
            }
            let ([ax, ay], [bx, by], [cx, cy]) = (step(&p[0]), step(&p[1]), step(&p[2]));
            match [&ax, &ay, &cx, &cy].map(is_zero) {
                [_, true, true, _] => draw(&mut cmds, 31, vec![ax, bx, by, cy]), // hvcurveto
                [true, _, _, true] => draw(&mut cmds, 30, vec![ay, bx, by, cx]), // vhcurveto
                [_, true, _, true] => draw(&mut cmds, 27, vec![ax, bx, by, cx]), // hhcurveto
                [true, _, true, _] => draw(&mut cmds, 26, vec![ay, bx, by, cy]), // vvcurveto
                _ => draw(&mut cmds, 8, vec![ax, ay, bx, by, cx, cy]),           // rrcurveto
            }
        }
        for (i, (op, _, args)) in cmds.into_iter().enumerate() {
            push_vals(&mut cs, &args, push_t2_int, 16);
            cs.push(op);
            if i == 0 {
                pieces.push(Piece { code: std::mem::take(&mut cs), contour: false });
            }
        }
        pieces.push(Piece { code: std::mem::take(&mut cs), contour: true });
    }
    pieces.push(Piece { code: cs, contour: false });
    pieces
}

/// Write contours that occur more than once, such as the letter in its accented forms, as
/// shared subroutines. Returns the subroutines and the charstrings.
fn share_contours(glyphs: Vec<Vec<Piece>>) -> (Vec<Vec<u8>>, Vec<Vec<u8>>) {
    let mut uses: BTreeMap<&[u8], usize> = BTreeMap::new();
    for p in glyphs.iter().flatten().filter(|p| p.contour) {
        *uses.entry(&p.code).or_default() += 1;
    }
    // A call takes up to 4 bytes, and a subroutine 4 more for its offset.
    let mut shared: Vec<(&[u8], usize)> = uses.into_iter().filter(|(code, n)| code.len() * (n - 1) > 4 * n + 4).collect();
    // The most used ones get the shortest numbers, around the middle of the list.
    shared.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    shared.truncate(65_000);
    let bias = match shared.len() {
        0..=1239 => 107,
        1240..=33899 => 1131,
        _ => 32768,
    };
    let mut slots: Vec<usize> = (0..shared.len()).collect();
    slots.sort_by_key(|i| (*i as i32 - bias).abs());
    let mut subrs = vec![Vec::new(); shared.len()];
    let mut number: BTreeMap<&[u8], i32> = BTreeMap::new();
    for (slot, (code, _)) in slots.into_iter().zip(shared) {
        subrs[slot] = code.to_vec();
        number.insert(code, slot as i32 - bias);
    }
    let write = |pieces: &Vec<Piece>| {
        let mut cs = Vec::new();
        for p in pieces {
            match number.get(&p.code[..]).filter(|_| p.contour) {
                Some(n) => {
                    push_t2_int(&mut cs, *n);
                    cs.push(29); // callgsubr
                }
                None => cs.extend(&p.code),
            }
        }
        cs
    };
    let codes = glyphs.iter().map(write).collect();
    (subrs, codes)
}

/// The outline of the default master as relative steps, to work out hint masks.
fn default_ops(contours: &[Drawn]) -> Vec<CubicOp> {
    let mut pen = (0, 0);
    let mut step = |p: &[Val; 2]| {
        let d = (p[0][0] - pen.0, p[1][0] - pen.1);
        pen = (p[0][0], p[1][0]);
        d
    };
    let mut ops = Vec::new();
    for c in contours {
        let (x, y) = step(&c.start);
        ops.push(CubicOp::Move(x, y));
        for (_, p) in &c.steps {
            let d: Vec<(i32, i32)> = p.iter().map(&mut step).collect();
            ops.push(match d[..] {
                [a, b, c] => CubicOp::Curve([a.0, a.1, b.0, b.1, c.0, c.1]),
                _ => CubicOp::Line(d[0].0, d[0].1),
            });
        }
    }
    ops
}

/// An INDEX, whose count has 32 bits in `CFF2`.
fn index(items: &[Vec<u8>]) -> Vec<u8> {
    let mut out = (items.len() as u32).to_be_bytes().to_vec();
    if items.is_empty() {
        return out;
    }
    let end = 1 + items.iter().map(|i| i.len()).sum::<usize>() as u32;
    let size = (4 - end.leading_zeros() as usize / 8).max(1);
    out.push(size as u8);
    let mut at = 1u32;
    for len in std::iter::once(0).chain(items.iter().map(|i| i.len())) {
        at += len as u32;
        out.extend(&at.to_be_bytes()[4 - size..]);
    }
    items.iter().for_each(|i| out.extend(i));
    out
}

/// Zones and standard stems of the font. The zones vary when every master has the same ones.
fn private_dict(project: &FontProject, model: &VariationModel, order: &[Option<&Glyph>], default_hints: &(Vec<HintGlyph>, FontHints)) -> Vec<u8> {
    let numbers = |(outlines, hints): &(Vec<HintGlyph>, FontHints)| {
        let stems: Vec<_> = outlines.iter().map(|o| crate::hints::stems(o, hints)).collect();
        let (blues, other) = hints.postscript_blues();
        let scale = blue_scale(&blues, &other, hints.upm as f32);
        let std = [hints.std_stem, std_vertical(&stems, hints)];
        (blues.len(), blues.into_iter().chain(other).chain(std).map(|v| v as f32).collect::<Vec<_>>(), scale)
    };
    let (blues, base, mut scale) = numbers(default_hints);
    let mut vals: Vec<Val> = base.iter().map(|v| vec![*v as i32]).collect();
    // Partial masters hold too few glyphs to measure: they get what the others give there.
    let wide = model.font_wide(project);
    let others: Vec<_> = wide.masters.iter().map(|m| numbers(&measured(project, &m.name, order))).collect();
    // Zones far from those of the default master are not the same zones.
    let near = default_hints.1.upm as f32 * 0.15;
    let zones = base.len() - 2;
    let same_zones = others.iter().all(|o| o.0 == blues && o.1.len() == base.len() && o.1.iter().zip(&base).take(zones).all(|(a, b)| (a - b).abs() <= near));
    for (i, v) in vals.iter_mut().enumerate() {
        let diff: Vec<f32> = if i >= zones {
            // The standard stems are the last two numbers of every master.
            others.iter().map(|o| o.1[o.1.len() + i - base.len()] - base[i]).collect()
        } else if same_zones {
            others.iter().map(|o| o.1[i] - base[i]).collect()
        } else {
            vec![0.0; others.len()]
        };
        let diff: Vec<f32> = model.masters.iter().map(|m| wide.value_at(&diff, &m.loc)).collect();
        v.extend(model.deltas(&diff).into_iter().map(|d| d as i32));
    }
    if same_zones {
        scale = others.iter().map(|o| o.2).fold(scale, f32::min);
    }
    let mut d = Vec::new();
    let std = vals.split_off(vals.len() - 2);
    let other = vals.split_off(blues);
    for (list, op) in [(vals, 6u8), (other, 7)] {
        // BlueValues and OtherBlues: each number counts from the one before it.
        let steps: Vec<Val> = (0..list.len()).map(|i| if i == 0 { list[0].clone() } else { minus(&list[i], &list[i - 1]) }).collect();
        if !steps.is_empty() {
            push_vals(&mut d, &steps, push_dict_int, 23);
            d.push(op);
        }
    }
    push_dict_real(&mut d, &format!("{:.6}", scale));
    d.extend([12, 9]); // BlueScale
    for (v, op) in std.iter().zip([10u8, 11]) {
        push_vals(&mut d, std::slice::from_ref(v), push_dict_int, 23);
        d.push(op); // StdHW, StdVW
    }
    d
}

/// What the hinter sees of every glyph in one master, and the zones measured from it.
fn measured(project: &FontProject, master: &str, order: &[Option<&Glyph>]) -> (Vec<HintGlyph>, FontHints) {
    let upm = project.masters.iter().find(|m| m.name == master).map_or(1000.0, |m| m.metrics.upm);
    let outlines: Vec<HintGlyph> = order
        .iter()
        .map(|g| g.and_then(|g| Some(crate::hints::outline(project, g.all_unicodes(), g.layers.get(master)?, master, upm))).unwrap_or_default())
        .collect();
    let hints = crate::hints::measure(project, master, &outlines);
    (outlines, hints)
}

pub(super) struct Cff2Outlines {
    pub(super) table: Vec<u8>,
    /// Advance deltas per glyph for `HVAR`.
    pub(super) advances: Vec<Vec<(Support, i16)>>,
    /// The drawn box of each glyph in the default master.
    pub(super) boxes: Vec<Option<(i16, i16, i16, i16)>>,
}

/// The `CFF2` table with every glyph in the order of `glyphs`.
pub(super) fn encode(project: &FontProject, model: &VariationModel, glyphs: &[CompiledGlyph], upm: f32) -> Cff2Outlines {
    let default = model.default_master.as_str();
    let order: Vec<Option<&Glyph>> = glyphs.iter().map(|g| project.glyphs.get(&g.name)).collect();
    let default_hints = measured(project, default, &order);

    // Region list of the font, and the sets of regions glyphs use. Set 0 has all masters.
    let mut regions: Vec<Support> = model.masters.iter().map(|m| m.support.clone()).collect();
    let mut sets: Vec<Vec<u16>> = vec![(0..regions.len() as u16).collect()];
    let (mut codes, mut advances, mut boxes) = (Vec::new(), Vec::new(), Vec::new());

    for (i, cg) in glyphs.iter().enumerate() {
        let layer = order[i].and_then(|g| g.layers.get(default).or_else(|| g.layers.get("Regular")).or_else(|| g.layers.values().next()));
        let (segs, base) = match layer {
            Some(l) => cubic_path(&flatten_layer_components(project, l, default)),
            // Glyphs the export adds by itself have straight sides.
            None => {
                let steps = |c: &Vec<TtPoint>| (0..c.len()).map(|k| if k == 0 { Seg::Move } else { Seg::Line }).collect::<Vec<_>>();
                (cg.contours.iter().flat_map(steps).collect(), cg.flat_points().iter().map(|p| (p.x as f32, p.y as f32)).collect())
            }
        };
        boxes.push(tight_box(&segs, &base));

        // The advance width goes along as one more point.
        let mut all = base.clone();
        all.push((cg.advance_width as f32, 0.0));
        let at = |l: &GlyphLayer, master: &str| {
            let (s, mut p) = cubic_path(&flatten_layer_components(project, l, master));
            p.push((l.advance_width.round().clamp(0.0, crate::checks::MAX_WIDTH), 0.0));
            (s == segs).then_some(p)
        };
        let mut found = order[i].map(|g| glyph_regions(model, g, &all, &at, true)).unwrap_or_default();
        let last = base.len();
        advances.push(found.iter().map(|r| (r.support.clone(), r.dx[last].round() as i16)).collect());
        found.retain(|r| r.dx[..last].iter().chain(&r.dy[..last]).any(|d| d.round() != 0.0));

        let set: Vec<u16> = found
            .iter()
            .map(|r| {
                regions.iter().position(|s| *s == r.support).unwrap_or_else(|| {
                    regions.push(r.support.clone());
                    regions.len() - 1
                }) as u16
            })
            .collect();
        let set = if set.is_empty() { 0 } else {
            sets.iter().position(|s| *s == set).unwrap_or_else(|| {
                sets.push(set);
                sets.len() - 1
            })
        };
        let val = |b: f32, deltas: &dyn Fn(&GvarRegion) -> f32| -> Val { std::iter::once(b as i32).chain(found.iter().map(|r| deltas(r).round() as i32)).collect() };
        let pts: Vec<[Val; 2]> = base.iter().enumerate().map(|(k, p)| [val(p.0, &|r| r.dx[k]), val(p.1, &|r| r.dy[k])]).collect();
        let drawn = contours(&segs, &pts);

        let peaks: Vec<Vec<f32>> = found
            .iter()
            .map(|r| {
                let loc: Vec<f32> = r.support.iter().map(|a| a.1).collect();
                found.iter().map(|o| support_scalar(&loc, &o.support)).collect()
            })
            .collect();
        let own;
        let outline = if order[i].is_some() {
            &default_hints.0[i]
        } else {
            own = cg.hint_glyph();
            &own
        };
        let (h, v) = crate::hints::stems(outline, &default_hints.1);
        let stems = [vary_stems(&h, &drawn, 1, &peaks), vary_stems(&v, &drawn, 0, &peaks)];
        codes.push(charstring(set, &drawn, &stems, found.len()));
    }

    let private = private_dict(project, model, &order, &default_hints);
    let sets: Vec<(Vec<u16>, &[Vec<i16>])> = sets.into_iter().map(|s| (s, &[][..])).collect();
    let store = encode_variation_stores(model.axes.len(), &regions, &sets);
    let (subrs, codes) = share_contours(codes);
    let charstrings = index(&codes);

    // Offsets take 5 bytes whatever their value, so the sizes are known beforehand.
    let offset = |d: &mut Vec<u8>, v: usize| {
        d.push(29);
        d.extend((v as i32).to_be_bytes());
    };
    let top = |store: usize, glyphs: usize, fonts: usize| {
        let mut d = Vec::new();
        if (upm - 1000.0).abs() > 0.5 {
            let k = format!("{:.9}", 1.0 / upm as f64);
            for v in [k.as_str(), "0", "0", k.as_str(), "0", "0"] {
                push_dict_real(&mut d, v);
            }
            d.extend([12, 7]); // FontMatrix
        }
        offset(&mut d, store);
        d.push(24); // vstore
        offset(&mut d, glyphs);
        d.push(17); // CharStrings
        offset(&mut d, fonts);
        d.extend([12, 36]); // FDArray
        d
    };
    let fonts = |private_at: usize| {
        let mut d = Vec::new();
        offset(&mut d, private.len());
        offset(&mut d, private_at);
        d.push(18); // Private
        index(&[d])
    };
    let subrs = index(&subrs);
    let store_at = 5 + top(0, 0, 0).len() + subrs.len();
    let glyphs_at = store_at + 2 + store.len();
    let fonts_at = glyphs_at + charstrings.len();
    let private_at = fonts_at + fonts(0).len();

    let head = top(store_at, glyphs_at, fonts_at);
    let mut table = vec![2, 0, 5]; // version 2.0, header size
    table.extend((head.len() as u16).to_be_bytes());
    table.extend(head);
    table.extend(subrs);
    table.extend((store.len() as u16).to_be_bytes());
    table.extend(store);
    table.extend(charstrings);
    table.extend(fonts(private_at));
    table.extend(private);
    Cff2Outlines { table, advances, boxes }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::instances::{instantiate, Location};
    use crate::model::{Element, MasterDef};

    /// Three weights, one of them with only some of the glyphs; lines, cubic and quadratic curves.
    fn project() -> FontProject {
        let mut p = FontProject::new("Cubic");
        p.masters.clear();
        p.glyphs.clear();
        p.axes = vec![DesignAxis { tag: "wght".into(), name: "Weight".into(), min: 100.0, default: 100.0, max: 900.0 }];
        for (name, v) in [("Thin", 100.0f32), ("Middle", 600.0), ("Black", 900.0)] {
            let metrics = FontMetrics { upm: 1000.0, ..FontMetrics::default() };
            p.masters.push(MasterDef { name: name.into(), location: [("wght".to_string(), v)].into(), metrics, partial: false });
        }
        let ring = |w: f32, kind: NodeKind| {
            let mut c = Contour::rect(50.0, 0.0, 300.0 + w, 700.0);
            let corners: Vec<Pt> = c.nodes.iter().map(|n| n.pt).collect();
            let node = |pt: Pt, kind: NodeKind| crate::model::Node { pt, kind, ..c.nodes[0].clone() };
            let mut nodes = Vec::new();
            for i in 0..4 {
                // From the middle of one side to the middle of the next, around the corner.
                let (a, b, d) = (corners[i], corners[(i + 1) % 4], corners[(i + 2) % 4]);
                let (from, to) = (a.lerp(b, 0.5), b.lerp(d, 0.5));
                nodes.push(node(from, NodeKind::Smooth));
                if kind == NodeKind::OffCurveQuad {
                    nodes.push(node(b, kind));
                } else {
                    nodes.extend([node(from.lerp(b, 0.55), kind), node(to.lerp(b, 0.55), kind)]);
                }
            }
            c.nodes = nodes;
            c
        };
        for (i, name) in ["bar", "cubic", "quad", "twice"].into_iter().enumerate() {
            let mut g = Glyph::new(name, Some(0x61 + i as u32));
            for (m, w) in [("Thin", 20.0f32), ("Middle", 90.0), ("Black", 260.0)] {
                if m == "Middle" && name != "bar" {
                    continue;
                }
                let shape = match name {
                    "bar" => Contour::rect(50.0, 0.0, w, 700.0),
                    "quad" => ring(w, NodeKind::OffCurveQuad),
                    _ => ring(w, NodeKind::OffCurveCubic),
                };
                let mut parts = vec![shape];
                if name == "twice" {
                    parts.push(Contour::rect(600.0, 100.0, w, 500.0));
                }
                g.layers.insert(m.into(), GlyphLayer::new(m, w + 400.0, vec![Element::outline("o", parts)]));
            }
            p.glyphs.insert(name.into(), g);
        }
        p
    }

    #[test]
    fn variable_otf_opens_again_with_the_same_masters() {
        let p = project();
        let font = try_compile_variable_otf(&p).expect("export");
        assert_eq!(&font[..4], b"OTTO");
        let back = crate::importers::import_ttf_bytes(&font).expect("import");
        assert_eq!(back.masters.len(), 3);
        // Every glyph at every master, and in between, whether or not that master draws it.
        for v in [100.0f32, 350.0, 600.0, 750.0, 900.0] {
            let at: Location = [("wght".to_string(), v)].into();
            let (a, b) = (instantiate(&p, &at, "x").unwrap(), instantiate(&back, &at, "x").unwrap());
            for (name, g) in &a.glyphs {
                let (l, r) = (&g.layers["x"], &b.glyphs[name].layers["x"]);
                assert!((l.advance_width - r.advance_width).abs() <= 1.0, "{} at {}: {} {}", name, v, l.advance_width, r.advance_width);
                let (s, q) = (tight_box(&cubic_path(l).0, &cubic_path(l).1).unwrap(), tight_box(&cubic_path(r).0, &cubic_path(r).1).unwrap());
                for (a, b) in [(s.0, q.0), (s.1, q.1), (s.2, q.2), (s.3, q.3)] {
                    assert!((a - b).abs() <= 1, "{} at {}: {:?} {:?}", name, v, s, q);
                }
            }
        }
        // A master that only draws the bar does not bend the other glyphs.
        let half: Location = [("wght".to_string(), 500.0)].into();
        let w = instantiate(&back, &half, "x").unwrap().glyphs["cubic"].layers["x"].advance_width;
        assert!((w - 540.0).abs() <= 1.0, "{}", w);
    }

    #[test]
    fn a_master_of_a_few_glyphs_does_not_bend_the_others() {
        let mut p = FontProject::new("Grid");
        p.masters.clear();
        p.glyphs.clear();
        for (tag, name) in [("wght", "Weight"), ("wdth", "Width")] {
            p.axes.retain(|a| a.tag != tag);
            p.axes.push(DesignAxis { tag: tag.into(), name: name.into(), min: 0.0, default: 0.0, max: 1000.0 });
        }
        let place = |w: f32, d: f32| -> Location { [("wght".to_string(), w), ("wdth".to_string(), d)].into() };
        // The corners do not add up, so the last one matters everywhere between.
        for (m, w, d, x) in [("Thin", 0.0, 0.0, 100.0f32), ("Wide", 0.0, 1000.0, 300.0), ("Bold", 1000.0, 0.0, 200.0), ("Both", 1000.0, 1000.0, 700.0), ("Middle", 600.0, 0.0, 150.0), ("Some", 600.0, 1000.0, 420.0), ("Inside", 600.0, 500.0, 260.0)] {
            p.masters.push(MasterDef { name: m.into(), location: place(w, d), metrics: FontMetrics { upm: 1000.0, ..FontMetrics::default() }, partial: false });
            for (i, g) in ["all", "corners"].into_iter().enumerate() {
                if g == "all" || !["Middle", "Some", "Inside"].contains(&m) {
                    let glyph = p.glyphs.entry(g.into()).or_insert_with(|| Glyph::new(g, Some(0x61 + i as u32)));
                    glyph.layers.insert(m.into(), GlyphLayer::new(m, x + 100.0, vec![Element::outline("o", vec![Contour::rect(50.0, 0.0, x, 700.0)])]));
                }
            }
        }
        for font in [try_compile_variable_otf(&p).unwrap(), try_compile_variable_ttf(&p).unwrap()] {
            let back = crate::importers::import_ttf_bytes(&font).expect("import");
            assert_eq!((back.masters.len(), back.glyphs["all"].layers.len(), back.glyphs["corners"].layers.len()), (7, 7, 4));
            for (w, d, corners) in [(500.0, 500.0, 325.0), (1000.0, 500.0, 450.0), (600.0, 1000.0, 540.0)] {
                let (a, b) = (instantiate(&p, &place(w, d), "x").unwrap(), instantiate(&back, &place(w, d), "x").unwrap());
                for g in ["all", "corners"] {
                    let (l, r) = (a.glyphs[g].layers["x"].advance_width, b.glyphs[g].layers["x"].advance_width);
                    assert!((l - r).abs() <= 1.0, "{} at {} {}: {} {}", g, w, d, l, r);
                }
                assert!((a.glyphs["corners"].layers["x"].advance_width - corners - 100.0).abs() <= 1.0);
            }
        }
    }

    #[test]
    fn stems_follow_their_points() {
        // A bar from 0 to 80 that grows to 200, with one region.
        let v = |a: i32, d: i32| vec![a, d];
        let at = |y: Val| [v(0, 0), y];
        let bar = Drawn { start: at(v(0, 0)), steps: vec![(Seg::Line, vec![at(v(80, 120))])] };
        let peaks = [vec![1.0f32]];
        assert_eq!(vary_stems(&[(0, 80)], std::slice::from_ref(&bar), 1, &peaks), [(v(0, 0), v(80, 120))]);
        // It runs into this one, which stays where it is.
        let other = Drawn { start: at(v(150, 0)), steps: vec![(Seg::Line, vec![at(v(170, 0))])] };
        assert_eq!(vary_stems(&[(0, 80), (150, 20)], &[bar, other], 1, &peaks).len(), 1);
    }

    #[test]
    fn numbers_stay_inside_the_stack_and_shared_contours_are_written_once() {
        // 40 numbers with 60 regions: the blends have to be split up.
        let vals: Vec<Val> = (0..40).map(|i| (0..61).map(|r| i + r).collect()).collect();
        let mut out = Vec::new();
        push_vals(&mut out, &vals, push_t2_int, 16);
        let (mut depth, mut deepest, mut last, mut i) = (0i32, 0, 0, 0);
        while i < out.len() {
            match out[i] {
                16 => depth -= 1 + last * 60,
                b => {
                    last = b as i32 - 139;
                    depth += 1;
                }
            }
            deepest = deepest.max(depth);
            i += 1;
        }
        assert_eq!(depth, 40);
        assert!(deepest <= STACK as i32, "{}", deepest);

        let piece = |c: u8, contour| Piece { code: vec![c; 30], contour };
        let (subrs, codes) = share_contours(vec![vec![piece(1, true)], vec![piece(2, false), piece(1, true)], vec![piece(3, true)]]);
        assert_eq!(subrs, [vec![1; 30]]);
        assert_eq!(codes.iter().map(|c| c.len()).collect::<Vec<_>>(), [2, 32, 30]);
    }
}
