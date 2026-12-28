//! Repairs masters that do not interpolate, without changing how they look: order, direction and
//! start of the contours, points that one of them lacks, and lines where another has a curve.

use crate::contour_ops::reverse;
use crate::geometry::{eval_cubic, eval_quad, flatten_contour};
use crate::model::{Contour, Element, FontProject, Glyph, GlyphLayer, Node, NodeKind, Pt};
use crate::variations::{better_order, in_box, kind_letter, other_start, signed_area};

/// A node and its number before the repair, if it had one.
type Known = (Node, Option<usize>);

/// An on-curve node and the handles between it and the next one.
#[derive(Clone)]
struct Part {
    on: Known,
    off: Vec<Known>,
}

/// Points between two that belong together: at most this many are added at once.
const REACH: usize = 6;
/// What adding a point costs, beside the squared distance of points that are paired.
const EXTRA: f32 = 0.03;

fn known(nodes: &[Node]) -> Vec<Known> {
    nodes.iter().cloned().map(|n| (n, None)).collect()
}

fn bare(nodes: &[Known]) -> Vec<Node> {
    nodes.iter().map(|n| n.0.clone()).collect()
}

/// `None` for contours that do not consist of whole lines and curves.
fn parts(c: &Contour) -> Option<Vec<Part>> {
    let n = c.nodes.len();
    let on: Vec<usize> = (0..n).filter(|i| c.nodes[*i].is_on_curve()).collect();
    if on.is_empty() || (!c.closed && (on[0] != 0 || on[on.len() - 1] != n - 1)) {
        return None;
    }
    let mut out = Vec::new();
    for (k, &i) in on.iter().enumerate() {
        let last = k + 1 == on.len();
        let len = if last && !c.closed { 0 } else { (on[(k + 1) % on.len()] + n - i - 1) % n };
        let off: Vec<Known> = (1..=len).map(|d| (i + d) % n).map(|j| (c.nodes[j].clone(), Some(j))).collect();
        let quads = off.iter().filter(|o| o.0.kind == NodeKind::OffCurveQuad).count();
        if quads != off.len() && (quads != 0 || off.len() != 2) {
            return None;
        }
        out.push(Part { on: (c.nodes[i].clone(), Some(i)), off });
    }
    Some(out)
}

/// The place at `t` of the line, the cubic curve or the run of quadratic curves between two points.
fn place(a: Pt, off: &[Node], b: Pt, t: f32) -> Pt {
    match off {
        [] => a.lerp(b, t),
        [p, q] if p.kind == NodeKind::OffCurveCubic => eval_cubic(a, p.pt, q.pt, b, t),
        run => {
            let k = ((t * run.len() as f32) as usize).min(run.len() - 1);
            eval_quad(joint(a, run, b, k), run[k].pt, joint(a, run, b, k + 1), t * run.len() as f32 - k as f32)
        }
    }
}

/// Where curve `k` of a run begins.
fn joint(a: Pt, run: &[Node], b: Pt, k: usize) -> Pt {
    match k {
        0 => a,
        k if k == run.len() => b,
        k => run[k - 1].pt.lerp(run[k].pt, 0.5),
    }
}

/// The same run with every curve cut in `by` equal pieces. Their joins stay halfway between the
/// handles, so no point is needed there.
fn refine(a: Pt, run: &[Node], b: Pt, by: usize) -> Vec<Node> {
    let mut out = Vec::new();
    for (k, h) in run.iter().enumerate() {
        let (p, q) = (joint(a, run, b, k), joint(a, run, b, k + 1));
        for i in 0..by {
            let (t, u) = (i as f32 / by as f32, (i + 1) as f32 / by as f32);
            let at = p.lerp(h.pt, t).lerp(h.pt.lerp(q, t), u);
            out.push(Node::off_quad(at.x, at.y));
        }
    }
    out
}

/// Cut a segment at rising places: the handles of every piece, and the points between them.
fn cut(a: Pt, off: &[Node], b: Pt, at: &[f32]) -> (Vec<Vec<Node>>, Vec<Node>) {
    let on = |p: Pt, kind| Node::on(p.x, p.y, kind);
    match off {
        [] => (vec![Vec::new(); at.len() + 1], at.iter().map(|t| on(a.lerp(b, *t), NodeKind::Corner)).collect()),
        [p, q] if p.kind == NodeKind::OffCurveCubic => {
            let (mut p0, mut p1, mut p2, mut from) = (a, p.pt, q.pt, 0.0);
            let (mut pieces, mut points) = (Vec::new(), Vec::new());
            for t in at {
                let u = (t - from) / (1.0 - from);
                let (l1, m, r2) = (p0.lerp(p1, u), p1.lerp(p2, u), p2.lerp(b, u));
                let (l2, r1) = (l1.lerp(m, u), m.lerp(r2, u));
                pieces.push(vec![Node::off_cubic(l1.x, l1.y), Node::off_cubic(l2.x, l2.y)]);
                (p0, p1, p2, from) = (l2.lerp(r1, u), r1, r2, *t);
                points.push(on(p0, NodeKind::Smooth));
            }
            pieces.push(vec![Node::off_cubic(p1.x, p1.y), Node::off_cubic(p2.x, p2.y)]);
            (pieces, points)
        }
        [h] => {
            let (mut p0, mut p1, mut from) = (a, h.pt, 0.0);
            let (mut pieces, mut points) = (Vec::new(), Vec::new());
            for t in at {
                let u = (t - from) / (1.0 - from);
                let (l, r) = (p0.lerp(p1, u), p1.lerp(b, u));
                pieces.push(vec![Node::off_quad(l.x, l.y)]);
                (p0, p1, from) = (l.lerp(r, u), r, *t);
                points.push(on(p0, NodeKind::Smooth));
            }
            pieces.push(vec![Node::off_quad(p1.x, p1.y)]);
            (pieces, points)
        }
        run => {
            // A run is only cut where its curves meet: anywhere else needs still more points.
            let run = refine(a, run, b, (at.len() + 1).div_ceil(run.len()));
            let (mut pieces, mut points, mut from) = (Vec::new(), Vec::new(), 0);
            for (i, t) in at.iter().enumerate() {
                let k = ((t * run.len() as f32).round() as usize).clamp(from + 1, run.len() - (at.len() - i));
                pieces.push(run[from..k].to_vec());
                points.push(on(joint(a, &run, b, k), NodeKind::Smooth));
                from = k;
            }
            pieces.push(run[from..].to_vec());
            (pieces, points)
        }
    }
}

/// Give two segments the same handles. `None` when one cannot be written like the other.
fn alike(a: (Pt, &[Known], Pt), b: (Pt, &[Known], Pt)) -> Option<(Vec<Known>, Vec<Known>)> {
    let raised = |s: Pt, e: Pt, like: &[Known]| -> Vec<Known> {
        let n = like.len() as f32;
        let at = |i: usize| if like[i].0.kind == NodeKind::OffCurveCubic { (i + 1) as f32 / 3.0 } else { (2 * i + 1) as f32 / (2.0 * n) };
        (0..like.len()).map(|i| (Node { pt: s.lerp(e, at(i)), name: None, selected: false, kind: like[i].0.kind }, None)).collect()
    };
    let cubic = |o: &[Known]| o[0].0.kind == NodeKind::OffCurveCubic;
    Some(match (a.1, b.1) {
        ([], []) => (Vec::new(), Vec::new()),
        ([], o) => (raised(a.0, a.2, o), o.to_vec()),
        (o, []) => (o.to_vec(), raised(b.0, b.2, o)),
        (x, y) if cubic(x) != cubic(y) => return None,
        (x, y) if x.len() == y.len() => (x.to_vec(), y.to_vec()),
        (x, y) => {
            let all = (x.len()..=12).find(|n| n % x.len() == 0 && n % y.len() == 0)?;
            let to = |s: (Pt, &[Known], Pt)| if s.1.len() == all { s.1.to_vec() } else { known(&refine(s.0, &bare(s.1), s.2, all / s.1.len())) };
            (to(a), to(b))
        }
    })
}

/// Quadratic curves as the same cubic ones.
fn cubed(list: Vec<Part>) -> Vec<Part> {
    let next: Vec<Pt> = (0..list.len()).map(|i| list[(i + 1) % list.len()].on.0.pt).collect();
    let mut out = Vec::new();
    for (p, b) in list.into_iter().zip(next) {
        if !p.off.first().is_some_and(|o| o.0.kind == NodeKind::OffCurveQuad) {
            out.push(p);
            continue;
        }
        let (run, a) = (bare(&p.off), p.on.0.pt);
        for (k, h) in run.iter().enumerate() {
            let (s, e) = (joint(a, &run, b, k), joint(a, &run, b, k + 1));
            let (q, r) = (s.lerp(h.pt, 2.0 / 3.0), e.lerp(h.pt, 2.0 / 3.0));
            let on = if k == 0 { p.on.clone() } else { (Node::on(s.x, s.y, NodeKind::Smooth), None) };
            out.push(Part { on, off: known(&[Node::off_cubic(q.x, q.y), Node::off_cubic(r.x, r.y)]) });
        }
    }
    out
}

/// A contour as the pairing sees it, everything within the box of the contour.
struct Side {
    pos: Vec<Pt>,
    /// Directions in and out of every point.
    dir: Vec<(Pt, Pt)>,
    /// Every segment as short lines, `STEPS` of them.
    lines: Vec<Vec<Pt>>,
}

const STEPS: usize = 48;

impl Side {
    fn new(list: &[Part], closed: bool) -> Self {
        let flat = Contour::new(list.iter().flat_map(|p| std::iter::once(&p.on).chain(&p.off)).map(|n| n.0.clone()).collect(), closed);
        let scaled = in_box(&flat);
        let (n, mut at) = (list.len(), 0);
        let mut pos = Vec::new();
        let mut handles = Vec::new();
        for p in list {
            pos.push(scaled[at]);
            handles.push(p.off.iter().enumerate().map(|(i, o)| Node { pt: scaled[at + 1 + i], ..o.0.clone() }).collect::<Vec<_>>());
            at += 1 + p.off.len();
        }
        let lines: Vec<Vec<Pt>> = (0..n).map(|i| (0..=STEPS).map(|s| place(pos[i], &handles[i], pos[(i + 1) % n], s as f32 / STEPS as f32)).collect()).collect();
        // Towards the first handle, or the next point, that is not in the same place.
        let ends = |i: usize| {
            let (a, b) = (pos[i], pos[(i + 1) % n]);
            let all: Vec<Pt> = std::iter::once(a).chain(handles[i].iter().map(|h| h.pt)).chain([b]).collect();
            let out = all.iter().find(|p| p.dist(a) > 1e-5).map_or(Pt::new(0.0, 0.0), |p| p.sub(a).norm());
            (out, all.iter().rev().find(|p| p.dist(b) > 1e-5).map_or(Pt::new(0.0, 0.0), |p| b.sub(*p).norm()))
        };
        let dir = (0..n).map(|i| (ends((i + n - 1) % n).1, ends(i).0)).collect();
        Side { pos, dir, lines }
    }

    /// How far along the way from point `i` to point `i + count` the points between them lie.
    fn shares(&self, i: usize, count: usize) -> Vec<f32> {
        let n = self.pos.len();
        let len = |k: usize| self.lines[k % n].windows(2).map(|w| w[0].dist(w[1])).sum::<f32>();
        let all: Vec<f32> = (i..i + count).map(len).collect();
        let total = all.iter().sum::<f32>().max(1e-6);
        all[..count - 1].iter().scan(0.0, |s, l| { *s += l; Some(*s / total) }).collect()
    }

    /// The parameter of segment `j` at a share of its length.
    fn along(&self, j: usize, share: f32) -> f32 {
        let l = &self.lines[j];
        let want = share * l.windows(2).map(|w| w[0].dist(w[1])).sum::<f32>();
        let mut done = 0.0;
        for (i, w) in l.windows(2).enumerate() {
            let d = w[0].dist(w[1]);
            if d > 0.0 && done + d >= want {
                return (i as f32 + (want - done) / d) / STEPS as f32;
            }
            done += d;
        }
        1.0
    }

    fn at(&self, j: usize, t: f32) -> Pt {
        let s = (t * STEPS as f32).clamp(0.0, STEPS as f32);
        let k = (s as usize).min(STEPS - 1);
        self.lines[j][k].lerp(self.lines[j][k + 1], s - k as f32)
    }

    /// Where to cut segment `j` for the points between `i` and `i + count` of `other`: where the
    /// curve runs the same way as there, else at the same share of the length.
    fn cuts(&self, j: usize, curved: bool, other: &Side, i: usize, count: usize) -> Vec<f32> {
        let plain: Vec<f32> = other.shares(i, count).iter().map(|s| self.along(j, *s)).collect();
        let turn = |k: usize, near: f32| -> Option<f32> {
            let (a, b) = other.dir[(i + k + 1) % other.pos.len()];
            if a.x * b.x + a.y * b.y < 0.99 {
                return None;
            }
            let way = |s: usize| self.lines[j][s + 1].sub(self.lines[j][s]).norm();
            let side = |s: usize| { let d = way(s); (d.x * b.y - d.y * b.x, d.x * b.x + d.y * b.y) };
            (0..STEPS - 1)
                .filter_map(|s| {
                    let ((x, ahead), (y, _)) = (side(s), side(s + 1));
                    // The direction of a short line is that of the curve in its middle.
                    (ahead > 0.0 && x != y && x * y <= 0.0).then(|| (s as f32 + 0.5 + x / (x - y)) / STEPS as f32)
                })
                .min_by(|x, y| (x - near).abs().total_cmp(&(y - near).abs()))
                .filter(|t| (t - near).abs() < 0.35)
        };
        let good = |v: &[f32]| v.iter().all(|t| (0.03..=0.97).contains(t)) && v.windows(2).all(|w| w[1] - w[0] > 0.03);
        let turned: Vec<f32> = plain.iter().enumerate().map(|(k, t)| if curved { turn(k, *t).unwrap_or(*t) } else { *t }).collect();
        if good(&turned) {
            return turned;
        }
        if good(&plain) { plain } else { (1..count).map(|k| k as f32 / count as f32).collect() }
    }
}

/// How two contours run beside each other: the points both begin at, then how many segments of
/// each make up the next piece. One of the two is always 1.
struct Pairing {
    start: (usize, usize),
    steps: Vec<(usize, usize)>,
    cost: f32,
}

fn turn(p: Pt, q: Pt) -> f32 {
    1.0 - (p.x * q.x + p.y * q.y)
}

/// A corner beside a point on a straight or smooth run would be cut off halfway between them.
const CUT_OFF: f32 = 0.15;

/// Cost of two points that belong together: their distance and how the lines through them turn.
fn meeting(a: &Side, i: usize, b: &Side, j: usize) -> f32 {
    let (p, q) = (turn(a.dir[i].0, a.dir[i].1), turn(b.dir[j].0, b.dir[j].1));
    let cut_off = if p.min(q) < 0.02 && p.max(q) > 0.15 { CUT_OFF } else { 0.0 };
    a.pos[i].dist(b.pos[j]).powi(2) + 0.02 * (turn(a.dir[i].0, b.dir[j].0) + turn(a.dir[i].1, b.dir[j].1)) + cut_off
}

/// `None` when the two are drawn too differently.
fn pair_up(a: &Side, b: &Side, closed: bool) -> Option<Pairing> {
    let (m, k) = (a.pos.len(), b.pos.len());
    let (xs, ys) = if closed { (m, k) } else { (m - 1, k - 1) };
    if xs == 0 || ys == 0 {
        return None;
    }
    let apart = |i: usize, j: usize| a.pos[i].dist(b.pos[j]).powi(2);
    let meet: Vec<f32> = (0..m * k).map(|n| meeting(a, n / k, b, n % k)).collect();
    // Points of one lying off the segment of the other.
    let stray = |s: &Side, i: usize, n: usize, o: &Side, j: usize| -> f32 {
        s.shares(i, n).iter().enumerate().map(|(d, f)| {
            let at = (i + d + 1) % s.pos.len();
            // The point added for it is never a corner.
            let corner = if turn(s.dir[at].0, s.dir[at].1) > 0.15 { CUT_OFF } else { 0.0 };
            EXTRA + corner + s.pos[at].dist(o.at(j, o.along(j, *f))).powi(2)
        }).sum()
    };
    let moves: Vec<(usize, usize)> = (1..=REACH + 1).map(|d| (d, 1)).chain((2..=REACH + 1).map(|d| (1, d))).collect();
    let mut costs = vec![f32::INFINITY; m * k * moves.len()];
    for i in 0..m {
        for j in 0..k {
            for (n, &(da, db)) in moves.iter().enumerate() {
                if da <= xs && db <= ys {
                    costs[(i * k + j) * moves.len() + n] = if da > 1 { stray(a, i, da, b, j) } else if db > 1 { stray(b, j, db, a, i) } else { 0.0 };
                }
            }
        }
    }
    let firsts: Vec<usize> = if closed { let mut f = vec![0, 1, 2, m / 4, m / 2, m * 3 / 4]; f.retain(|i| *i < m); f.sort(); f.dedup(); f } else { vec![0] };
    let mut best: Option<Pairing> = None;
    let mut sum = vec![(f32::INFINITY, (0, 0)); (xs + 1) * (ys + 1)];
    for &i0 in &firsts {
        for j0 in 0..if closed { k } else { 1 } {
            if apart(i0, j0) > 1.0 {
                continue;
            }
            sum.fill((f32::INFINITY, (0, 0)));
            sum[0].0 = meet[i0 * k + j0];
            for x in 0..xs {
                for y in 0..ys {
                    let (here, _) = sum[x * (ys + 1) + y];
                    if here == f32::INFINITY {
                        continue;
                    }
                    let (i, j) = ((i0 + x) % m, (j0 + y) % k);
                    for (n, &(da, db)) in moves.iter().enumerate() {
                        let (tx, ty) = (x + da, y + db);
                        if tx > xs || ty > ys {
                            continue;
                        }
                        let (ti, tj) = ((i0 + tx) % m, (j0 + ty) % k);
                        let home = closed && tx == xs && ty == ys;
                        if !home && apart(ti, tj) > 1.0 {
                            continue;
                        }
                        let c = here + costs[(i * k + j) * moves.len() + n] + if home { 0.0 } else { meet[ti * k + tj] };
                        let slot = &mut sum[tx * (ys + 1) + ty];
                        if c < slot.0 {
                            *slot = (c, (da, db));
                        }
                    }
                }
            }
            let end = sum[xs * (ys + 1) + ys].0;
            if end < best.as_ref().map_or(f32::INFINITY, |b| b.cost - 1e-6) {
                let (mut x, mut y, mut steps) = (xs, ys, Vec::new());
                while (x, y) != (0, 0) {
                    let (da, db) = sum[x * (ys + 1) + y].1;
                    steps.push((da, db));
                    (x, y) = (x - da, y - db);
                }
                steps.reverse();
                best = Some(Pairing { start: (i0, j0), steps, cost: end });
            }
        }
    }
    // Thin and heavy drawings of one letter stay below this, other shapes seldom do.
    best.filter(|p| p.cost / p.steps.len() as f32 <= 0.24)
}

/// Do contours with the same kinds of nodes clearly pair wrongly, because each has a point that
/// the other lacks? Node 0 of `a` meets node `r` of `b`.
fn crossed(a: &Contour, b: &Contour, r: usize) -> bool {
    let (Some(pa), Some(pb)) = (parts(a), parts(b)) else { return false };
    let first = pa[0].on.1.map(|f| (f + r) % b.nodes.len());
    let Some(j0) = pb.iter().position(|p| p.on.1 == first) else { return false };
    let (sa, sb) = (Side::new(&pa, a.closed), Side::new(&pb, b.closed));
    let now: f32 = (0..pa.len()).map(|i| meeting(&sa, i, &sb, (j0 + i) % pb.len())).sum();
    pair_up(&sa, &sb, a.closed).is_some_and(|p| p.steps.iter().any(|s| *s != (1, 1)) && p.cost < now * 0.4 && now - p.cost > 0.1)
}

/// Both contours with the same points, the second one starting where the first does.
fn matched(a: &Contour, b: &Contour) -> Option<(Vec<Known>, Vec<Known>)> {
    let (mut pa, mut pb) = (parts(a)?, parts(b)?);
    let has = |l: &[Part], kind| l.iter().flat_map(|p| &p.off).any(|o| o.0.kind == kind);
    if has(&pa, NodeKind::OffCurveCubic) || has(&pb, NodeKind::OffCurveCubic) {
        (pa, pb) = (cubed(pa), cubed(pb));
    }
    let (sa, sb) = (Side::new(&pa, a.closed), Side::new(&pb, a.closed));
    let pairing = pair_up(&sa, &sb, a.closed)?;
    let (m, k) = (pa.len(), pb.len());
    let (mut i, mut j) = pairing.start;
    let (mut out_a, mut out_b): (Vec<Known>, Vec<Known>) = (Vec::new(), Vec::new());
    for (da, db) in pairing.steps {
        // The segments of each side in this piece, with the points they begin at.
        let own = |l: &[Part], from: usize, n: usize| -> Vec<Part> { (0..n).map(|d| l[(from + d) % l.len()].clone()).collect() };
        let split = |l: &[Part], at: usize, cuts: Vec<f32>| -> Vec<Part> {
            let (p, end) = (&l[at], l[(at + 1) % l.len()].on.0.pt);
            let (pieces, points) = cut(p.on.0.pt, &bare(&p.off), end, &cuts);
            std::iter::once(p.on.clone()).chain(known(&points)).zip(pieces).map(|(on, off)| Part { on, off: known(&off) }).collect()
        };
        let (x, y) = match (da, db) {
            (1, 1) => (own(&pa, i, 1), own(&pb, j, 1)),
            (n, 1) => (own(&pa, i, n), split(&pb, j, sb.cuts(j, !pb[j].off.is_empty(), &sa, i, n))),
            (_, n) => (split(&pa, i, sa.cuts(i, !pa[i].off.is_empty(), &sb, j, n)), own(&pb, j, n)),
        };
        (i, j) = ((i + da) % m, (j + db) % k);
        let next = |l: &[Part], d: usize, end: Pt| l.get(d + 1).map_or(end, |p| p.on.0.pt);
        for d in 0..x.len() {
            let (ea, eb) = (next(&x, d, pa[i].on.0.pt), next(&y, d, pb[j].on.0.pt));
            let (oa, ob) = alike((x[d].on.0.pt, &x[d].off, ea), (y[d].on.0.pt, &y[d].off, eb))?;
            out_a.push(x[d].on.clone());
            out_a.extend(oa);
            out_b.push(y[d].on.clone());
            out_b.extend(ob);
        }
    }
    if a.closed {
        // The first contour keeps its first node.
        let first = out_a.iter().enumerate().filter_map(|(i, n)| Some((n.1?, i))).min().map_or(0, |f| f.1);
        out_a.rotate_left(first);
        out_b.rotate_left(first);
    } else {
        out_a.push(pa[i].on.clone());
        out_b.push(pb[j].on.clone());
    }
    Some((out_a, out_b))
}

/// Places of the visible contours: element and contour in it.
fn slots(l: &GlyphLayer) -> Vec<(usize, usize)> {
    l.elements.iter().enumerate().filter(|(_, e)| e.visible).flat_map(|(i, e)| (0..e.contours.len()).map(move |c| (i, c))).collect()
}

/// Why the points of an element are left alone.
fn held(e: &Element) -> Option<&'static str> {
    if e.locked {
        Some("is locked")
    } else if !e.balls.is_empty() {
        Some("is drawn from balls")
    } else {
        (!e.filters.is_empty()).then_some("has a live filter")
    }
}

/// Move the curved paths of points along with them. Gives the number of paths whose point is gone.
fn follow(l: &mut GlyphLayer, to: impl Fn(usize, usize) -> Option<(usize, usize)>) -> usize {
    let before = l.sigma_trajectories.len();
    l.sigma_trajectories.retain_mut(|s| match to(s.contour_idx, s.node_idx) {
        Some(n) => {
            (s.contour_idx, s.node_idx) = n;
            true
        }
        None => false,
    });
    before - l.sigma_trajectories.len()
}

/// Do two sets of contours fill the same area? Curves are drawn with `steps` lines.
fn same_fill(a: &[Contour], b: &[Contour], steps: usize) -> bool {
    let lines = |l: &[Contour]| l.iter().map(|c| flatten_contour(c, steps)).collect::<Vec<_>>();
    let (a, b) = (lines(a), lines(b));
    let all = || a.iter().chain(&b).flatten();
    let (lo, hi) = all().fold((f32::INFINITY, f32::NEG_INFINITY), |r, p| (r.0.min(p.y), r.1.max(p.y)));
    let rows = 240;
    let wrong: f32 = (0..rows).map(|r| {
        let y = lo + (hi - lo) * (r as f32 + 0.5037) / rows as f32;
        let mut hits: Vec<(f32, i32, i32)> = Vec::new();
        for (side, set) in [&a, &b].into_iter().enumerate() {
            for l in set {
                for i in 0..l.len() {
                    let (p, q) = (l[i], l[(i + 1) % l.len()]);
                    if (p.y <= y) != (q.y <= y) {
                        let way = if q.y > p.y { 1 } else { -1 };
                        hits.push((p.x + (y - p.y) / (q.y - p.y) * (q.x - p.x), way * (1 - side as i32), way * side as i32));
                    }
                }
            }
        }
        hits.sort_by(|p, q| p.0.total_cmp(&q.0));
        let (mut wa, mut wb, mut wrong) = (0, 0, 0.0);
        for w in hits.windows(2) {
            (wa, wb) = (wa + w[0].1, wb + w[0].2);
            if (wa != 0) != (wb != 0) {
                wrong += w[1].0 - w[0].0;
            }
        }
        wrong
    }).sum();
    // Level curves leave a little through rounding.
    wrong < 3.0
}

/// What a repair did and what stood in its way, a line each.
#[derive(Default)]
pub struct Report {
    pub done: Vec<String>,
    pub held: Vec<String>,
}

fn note(list: &mut Vec<String>, line: String) {
    if !list.contains(&line) {
        list.push(line);
    }
}

/// Put the components of `l` in the order of `like`, when they are the same ones.
fn order_parts(like: &GlyphLayer, l: &mut GlyphLayer) -> bool {
    let list = |l: &GlyphLayer| -> Vec<usize> { (0..l.elements.len()).filter(|i| l.elements[*i].visible && l.elements[*i].component_ref.is_some()).collect() };
    let (a, b) = (list(like), list(l));
    let name = |l: &GlyphLayer, i: usize| l.elements[i].component_ref.clone();
    if a.len() != b.len() || !l.color_layers.is_empty() || b.iter().any(|i| !l.elements[*i].contours.is_empty() || l.elements[*i].locked) || a.iter().zip(&b).all(|(x, y)| name(like, *x) == name(l, *y)) {
        return false;
    }
    let mut left = b.clone();
    let mut picked = Vec::new();
    for x in &a {
        let near = |y: &usize| like.elements[*x].offset.dist(l.elements[*y].offset);
        let Some(at) = (0..left.len()).filter(|i| name(l, left[*i]) == name(like, *x)).min_by(|p, q| near(&left[*p]).total_cmp(&near(&left[*q]))) else { return false };
        picked.push(l.elements[left.remove(at)].clone());
    }
    b.iter().zip(picked).for_each(|(slot, e)| l.elements[*slot] = e);
    true
}

/// Match the masters of a glyph to `main`, which may itself gain points that others have.
/// No outline changes its look.
pub fn repair(project: &FontProject, glyph: &Glyph, main: &str) -> (Glyph, Report) {
    let (mut g, mut report) = (glyph.clone(), Report::default());
    if crate::variations::why_incompatible_with(project, glyph, main).is_empty() {
        return (g, report);
    }
    let others: Vec<&str> = project.masters.iter().map(|m| m.name.as_str()).filter(|m| *m != main && glyph.layers.contains_key(*m)).collect();
    // The master matched against is taken out while the others are worked on.
    let Some(mut home) = g.layers.remove(main) else { return (glyph.clone(), report) };
    let letters = |c: &Contour| c.nodes.iter().map(kind_letter).collect::<Vec<_>>();
    // Contours whose points differ in some master. Once one gained points, equal numbers in
    // another may mean other points, so these are always compared by shape.
    let mut uneven = vec![false; home.all_contours().len()];
    // A point found in the last master still has to reach the first one.
    for round in 0..10 {
        let mut changed = false;
        for name in &others {
            let Some(l) = g.layers.get_mut(*name) else { continue };
            if order_parts(&home, l) {
                changed = true;
                note(&mut report.done, format!("{}: order of components", name));
            }
            let (sa, sb) = (slots(&home), slots(l));
            if sa.len() != sb.len() {
                continue;
            }
            let order = better_order(&home.all_contours(), &l.all_contours());
            if let Some(order) = order {
                let moved = order.iter().enumerate().filter(|(to, from)| sb[*to].0 != sb[**from].0).flat_map(|(to, from)| [sb[to].0, sb[*from].0]);
                let stuck = moved.map(|e| &l.elements[e]).find_map(held).or((!l.color_layers.is_empty()).then_some("has colour layers"));
                if let Some(why) = stuck.filter(|_| order.iter().enumerate().any(|(to, from)| sb[to].0 != sb[*from].0)) {
                    note(&mut report.held, format!("{}: contour order kept, a shape {}", name, why));
                } else {
                    let all: Vec<Contour> = l.all_contours().into_iter().cloned().collect();
                    for (to, from) in order.iter().enumerate() {
                        l.elements[sb[to].0].contours[sb[to].1] = all[*from].clone();
                    }
                    follow(l, |c, n| Some((order.iter().position(|f| *f == c)?, n)));
                    changed = true;
                    note(&mut report.done, format!("{}: contour order", name));
                }
            }
            changed |= turn_round(project, &home, l, name, &mut report);
            if round == 0 {
                for (i, (a, b)) in home.all_contours().iter().zip(l.all_contours()).enumerate() {
                    let start = other_start(a, b);
                    let r = start.unwrap_or(0);
                    uneven[i] |= if start.is_none() && letters(a) != letters(b) { true } else { a.closed == b.closed && crossed(a, b, r) };
                }
                continue;
            }
            for i in 0..sa.len() {
                let (ea, eb) = (&home.elements[sa[i].0], &l.elements[sb[i].0]);
                let (a, b) = (&ea.contours[sa[i].1], &eb.contours[sb[i].1]);
                if a.closed != b.closed || (a.closed && signed_area(a) * signed_area(b) < 0.0) {
                    continue;
                }
                let start = other_start(a, b);
                if start.is_none() && !uneven[i] {
                    continue;
                }
                if let Some(why) = held(eb) {
                    note(&mut report.held, format!("{} contour {}: {}", name, i, why));
                    continue;
                }
                if let Some(r) = start {
                    let c = &mut l.elements[sb[i].0].contours[sb[i].1];
                    let n = c.nodes.len();
                    c.nodes.rotate_left(r);
                    follow(l, |c, k| Some((c, if c == i { (k + n - r) % n } else { k })));
                    changed = true;
                    note(&mut report.done, format!("{} contour {}: start point", name, i));
                    continue;
                }
                let Some((na, nb)) = matched(a, b) else {
                    note(&mut report.held, format!("{} contour {}: drawn too differently from {}", name, i, main));
                    continue;
                };
                let same = |new: &[Known], c: &Contour| new.len() == c.nodes.len() && new.iter().zip(&c.nodes).all(|(x, y)| x.0 == *y);
                if !same(&na, a) {
                    if let Some(why) = held(ea) {
                        note(&mut report.held, format!("{} contour {}: {}", main, i, why));
                        continue;
                    }
                }
                let mut put = |l: &mut GlyphLayer, slot: (usize, usize), new: Vec<Known>, name: &str| {
                    let c = &mut l.elements[slot.0].contours[slot.1];
                    if same(&new, c) {
                        return;
                    }
                    let (more, turned) = (new.len() as i64 - c.nodes.len() as i64, new.iter().find_map(|n| n.1) != Some(0));
                    let kinds = |list: &mut dyn Iterator<Item = &Node>| list.filter(|n| !n.is_on_curve()).count();
                    let raised = kinds(&mut new.iter().map(|n| &n.0)) > kinds(&mut c.nodes.iter());
                    c.nodes = bare(&new);
                    let lost = follow(l, |c, k| if c == i { Some((c, new.iter().position(|n| n.1 == Some(k))?)) } else { Some((c, k)) });
                    let what = match (more != 0, raised, turned) {
                        (true, true, _) => format!("{} points and handles added", more),
                        (true, false, _) => format!("{} points added", more),
                        _ => if turned { "start point".into() } else { "curves rewritten".into() },
                    };
                    note(&mut report.done, format!("{} contour {}: {}", name, i, what));
                    if lost > 0 {
                        note(&mut report.done, format!("{} contour {}: {} curved paths of replaced handles removed", name, i, lost));
                    }
                };
                if same(&na, a) && same(&nb, b) {
                    continue;
                }
                put(&mut home, sa[i], na, main);
                put(l, sb[i], nb, name);
                changed = true;
            }
        }
        if !changed && round > 0 {
            break;
        }
    }
    g.layers.insert(main.to_string(), home);
    (g, report)
}

/// Reverse the contours of `l` that run against those of `like`, as long as the same area is filled.
fn turn_round(project: &FontProject, like: &GlyphLayer, l: &mut GlyphLayer, name: &str, report: &mut Report) -> bool {
    let sb = slots(l);
    let against: Vec<usize> = like.all_contours().iter().zip(l.all_contours()).enumerate().filter(|(_, (a, b))| a.closed && b.closed && signed_area(a) * signed_area(b) < 0.0).map(|(i, _)| i).collect();
    if against.is_empty() {
        return false;
    }
    let before = crate::ttf_compiler::resolved_layer_contours(project, l, name, 0);
    let mut turned = false;
    // All of them at once, else each that can.
    for set in std::iter::once(against.clone()).chain(against.iter().map(|i| vec![*i])) {
        if let Some(why) = set.iter().find_map(|i| held(&l.elements[sb[*i].0])) {
            if set.len() == 1 {
                note(&mut report.held, format!("{} contour {}: {}", name, set[0], why));
            }
            continue;
        }
        let mut new = l.clone();
        for i in &set {
            let c = &mut new.elements[sb[*i].0].contours[sb[*i].1];
            reverse(c);
            let n = c.nodes.len();
            follow(&mut new, |c, k| Some((c, if c == *i { (n - k) % n } else { k })));
        }
        if !same_fill(&before, &crate::ttf_compiler::resolved_layer_contours(project, &new, name, 0), 12) {
            if set.len() == 1 {
                note(&mut report.held, format!("{} contour {}: reversing it would change what is filled", name, set[0]));
            }
            continue;
        }
        *l = new;
        turned = true;
        for i in &set {
            note(&mut report.done, format!("{} contour {}: direction", name, i));
        }
        if set.len() == against.len() {
            break;
        }
    }
    turned
}

/// The `match_masters` action: `text` names the master to match, else the default one.
pub fn run_action(p: &mut FontProject, text: &str, glyphs: &[String]) -> Result<String, String> {
    let main = if text.trim().is_empty() { p.default_master_name() } else { text.trim().to_string() };
    if !p.masters.iter().any(|m| m.name == main) {
        return Err(format!("no master named `{}`", main));
    }
    let (mut done, mut left): (Vec<(String, Vec<String>)>, Vec<(String, Vec<String>)>) = (Vec::new(), Vec::new());
    for name in glyphs {
        let Some(g) = p.glyphs.get(name) else { return Err(format!("no glyph named `{}`", name)) };
        if g.layers.len() < 2 {
            continue;
        }
        if !g.layers.contains_key(&main) {
            left.push((name.clone(), vec![format!("not drawn in {}", main)]));
            continue;
        }
        // Adding points to some masters would shift what moved points and corner shapes name.
        if crate::effects::names_points(g) {
            if !crate::variations::why_incompatible_with(p, g, &main).is_empty() {
                left.push((name.clone(), vec!["has a live filter that names points by number; remove or expand it first".into()]));
            }
            continue;
        }
        let (new, report) = repair(p, g, &main);
        let mut why = crate::variations::why_incompatible_with(p, &new, &main);
        if !why.is_empty() {
            why.extend(report.held);
            left.push((name.clone(), why));
        }
        if !report.done.is_empty() {
            p.glyphs.insert(name.clone(), new);
            done.push((name.clone(), report.done));
        }
    }
    if done.is_empty() && left.is_empty() {
        return Ok("nothing to change".into());
    }
    let mut out = format!("{} repaired, {} still differ", done.len(), left.len());
    for (word, list) in [("repaired", &done), ("not repaired", &left)] {
        for (name, what) in list.iter().take(40) {
            out.push_str(&format!("\n{} {}: {}", word, name, what.join("; ")));
        }
        if list.len() > 40 {
            out.push_str(&format!("\n{}: {} more glyphs", word, list.len() - 40));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::SigmaTrajectory;

    fn corner(x: f32, y: f32) -> Node {
        Node::on(x, y, NodeKind::Corner)
    }

    fn poly(points: &[(f32, f32)]) -> Contour {
        Contour::new(points.iter().map(|p| corner(p.0, p.1)).collect(), true)
    }

    /// A circle of four cubic curves, clockwise from the left.
    fn ring(x: f32, y: f32, r: f32) -> Contour {
        let k = r * 0.5523;
        let on = |x, y| Node::on(x, y, NodeKind::Smooth);
        let c = Node::off_cubic;
        Contour::new(vec![on(x - r, y), c(x - r, y + k), c(x - k, y + r), on(x, y + r), c(x + k, y + r), c(x + r, y + k), on(x + r, y), c(x + r, y - k), c(x + k, y - r), on(x, y - r), c(x - k, y - r), c(x - r, y - k)], true)
    }

    fn turned(mut c: Contour) -> Contour {
        reverse(&mut c);
        c
    }

    /// Run the action on a glyph with these contours in Thin, Regular and Black.
    fn run(layers: [Vec<Contour>; 3]) -> (FontProject, String) {
        let mut p = FontProject::new("Test");
        let mut g = Glyph::new("a", None);
        for (m, c) in ["Thin", "Regular", "Black"].into_iter().zip(layers) {
            g.layers.insert(m.into(), GlyphLayer::new(m, 500.0, vec![Element::outline("o", c)]));
        }
        p.glyphs.insert("a".into(), g);
        let old = p.glyphs["a"].clone();
        let said = crate::actions::run(&mut p, "match_masters", "", &["a".into()]).unwrap();
        // Nothing may look different, whatever was done.
        for (m, l) in &p.glyphs["a"].layers {
            let of = |l: &GlyphLayer| l.all_contours().into_iter().cloned().collect::<Vec<_>>();
            let (was, now) = (of(&old.layers[m]), of(l));
            assert!(same_fill(&was, &now, 200), "{}", m);
            assert!(was.iter().all(|a| now.iter().any(|b| far(a, b) < 0.05 && far(b, a) < 0.05)), "{}: {}", m, said);
        }
        (p, said)
    }

    /// Farthest a point of `a` lies from the lines of `b`.
    fn far(a: &Contour, b: &Contour) -> f32 {
        let (pa, pb) = (flatten_contour(a, 40), flatten_contour(b, 200));
        let near = |p: &Pt| (0..pb.len()).map(|i| {
            let (s, e) = (pb[i], pb[(i + 1) % pb.len()]);
            let d = e.sub(s);
            let t = (((p.x - s.x) * d.x + (p.y - s.y) * d.y) / (d.x * d.x + d.y * d.y).max(1e-9)).clamp(0.0, 1.0);
            p.dist(s.lerp(e, t))
        }).fold(f32::INFINITY, f32::min);
        pa.iter().map(near).fold(0.0, f32::max)
    }

    fn fits(p: &FontProject) -> bool {
        crate::variations::unmatched(p).is_empty() && crate::variations::why_incompatible(p, &p.glyphs["a"]).is_empty()
    }

    #[test]
    fn order_direction_and_start_are_repaired() {
        let o = |r: f32| vec![ring(250.0, 250.0, 250.0), turned(ring(250.0, 250.0, r))];
        let mut odd = o(100.0);
        odd.reverse();
        odd.iter_mut().for_each(reverse);
        odd[0].nodes.rotate_left(3);
        odd[1].nodes.rotate_left(6);
        let (p, said) = run([o(230.0), o(170.0), odd]);
        assert!(fits(&p), "{}", said);
        assert!(["contour order", "direction", "start point"].iter().all(|w| said.contains(w)), "{}", said);
        assert!(said.contains("1 repaired, 0 still differ"), "{}", said);
    }

    #[test]
    fn a_direction_that_fills_a_counter_is_left_and_named() {
        let solid = vec![ring(250.0, 250.0, 250.0), ring(250.0, 250.0, 100.0)];
        let o = vec![ring(250.0, 250.0, 250.0), turned(ring(250.0, 250.0, 100.0))];
        let (p, said) = run([o.clone(), o, solid]);
        assert!(!fits(&p));
        assert!(said.contains("0 repaired, 1 still differ") && said.contains("would change what is filled"), "{}", said);
    }

    #[test]
    fn missing_points_reach_every_master() {
        // Two masters have a point each that the others lack, so their numbers are equal.
        let (p, said) = run([
            vec![poly(&[(0.0, 0.0), (0.0, 700.0), (50.0, 700.0), (50.0, 300.0), (50.0, 0.0)])],
            vec![poly(&[(0.0, 0.0), (0.0, 700.0), (90.0, 700.0), (90.0, 0.0)])],
            vec![poly(&[(0.0, 0.0), (0.0, 350.0), (0.0, 700.0), (200.0, 700.0), (200.0, 0.0)])],
        ]);
        assert!(fits(&p), "{}", said);
        assert_eq!(p.glyphs["a"].layers["Thin"].all_contours()[0].nodes.len(), 6, "{}", said);
    }

    #[test]
    fn equal_numbers_of_other_points_are_told_apart() {
        // A bowl like a U: turned by half, its nodes have the same kinds again.
        let bowl = |x: f32, extra: Option<usize>| {
            let mut c = Contour::new(vec![corner(0.0, 0.0), corner(x, 0.0), corner(x, 500.0), corner(200.0 + x, 500.0), corner(200.0 + x, 0.0), corner(200.0 + 2.0 * x, 0.0), corner(200.0 + 2.0 * x, 700.0), corner(0.0, 700.0)], true);
            if let Some(i) = extra {
                let at = c.nodes[i].pt.lerp(c.nodes[(i + 1) % 8].pt, 0.4);
                c.nodes.insert(i + 1, corner(at.x, at.y));
            }
            vec![c]
        };
        let (p, said) = run([bowl(80.0, None), bowl(100.0, Some(1)), bowl(180.0, Some(6))]);
        assert!(fits(&p), "{}", said);
        let count = |m: &str| p.glyphs["a"].layers[m].all_contours()[0].nodes.len();
        assert_eq!((count("Thin"), count("Regular"), count("Black")), (10, 10, 10), "{}", said);
        // What interpolates already is left as it was drawn.
        let (_, said) = run([bowl(80.0, Some(1)), bowl(100.0, Some(1)), bowl(180.0, Some(0))]);
        assert!(said.contains("nothing to change"), "{}", said);
        // Kinds that only line up turned round are no other start point.
        let half = |extra: usize| { let mut c = ring(250.0, 250.0, 250.0); c.nodes.splice(extra + 1..extra + 3, []); c };
        assert_eq!(other_start(&half(0), &half(6)), None);
    }

    #[test]
    fn corners_and_rings_meet_their_like() {
        // The extra point of one master lies close to a corner of the other.
        let bar = |x: f32| poly(&[(0.0, 0.0), (0.0, 700.0), (x, 700.0), (x, 0.0)]);
        let mut more = bar(150.0);
        more.nodes.insert(2, corner(100.0, 700.0));
        let mut other = bar(60.0);
        other.nodes.insert(3, corner(60.0, 600.0));
        let (p, said) = run([vec![other], vec![bar(90.0)], vec![more]]);
        assert!(fits(&p), "{}", said);
        let corners = |m: &str| { let c = p.glyphs["a"].layers[m].all_contours()[0].clone(); (0..c.nodes.len()).filter(|i| c.nodes[*i].pt.y == 700.0 && c.nodes[(*i + 1) % c.nodes.len()].pt.y < 700.0).collect::<Vec<_>>() };
        assert_eq!((corners("Thin"), corners("Black")), (corners("Regular"), corners("Regular")), "{}", said);
        // A thin ring with its two circles swapped and turned round.
        let thin = |w: f32| vec![ring(250.0, 250.0, 250.0), turned(ring(250.0, 250.0, 250.0 - w))];
        let mut odd = thin(40.0);
        odd.reverse();
        odd.iter_mut().for_each(reverse);
        let (p, said) = run([thin(20.0), thin(30.0), odd]);
        assert!(fits(&p) && said.contains("contour order"), "{}", said);
        assert_eq!(p.glyphs["a"].layers["Black"].all_contours()[0].bounds().unwrap().0, 0.0);
    }

    #[test]
    fn curves_are_cut_and_lines_become_curves() {
        // The circle of one master has no point at the top; a side of the other is straight.
        let mut half = ring(250.0, 250.0, 200.0);
        let k = 200.0 * 4.0 / 3.0;
        half.nodes.splice(1..6, [Node::off_cubic(50.0, 250.0 + k), Node::off_cubic(450.0, 250.0 + k)]);
        let mut flat = ring(250.0, 250.0, 250.0);
        flat.nodes.drain(7..9);
        let (p, said) = run([half, ring(250.0, 250.0, 220.0), flat].map(|c| vec![c]));
        assert!(fits(&p), "{}", said);
        // The point is added where the curve is level, as in the other masters.
        let top = p.glyphs["a"].layers["Thin"].all_contours()[0].nodes[3].clone();
        assert!((top.pt.x - 250.0).abs() < 0.5 && (top.pt.y - 450.0).abs() < 0.5, "{:?}", top);
    }

    #[test]
    fn quadratic_runs_and_cubic_curves_meet() {
        let q = Node::off_quad;
        let run_of = |off: Vec<Node>| Contour::new([vec![corner(0.0, 0.0)], off, vec![corner(300.0, 300.0), corner(300.0, 0.0)]].concat(), true);
        let one = run_of(vec![q(0.0, 300.0)]);
        let two = run_of(vec![q(0.0, 160.0), q(140.0, 300.0)]);
        let three = run_of(vec![q(0.0, 100.0), q(80.0, 220.0), q(200.0, 300.0)]);
        let (p, said) = run([vec![one.clone()], vec![two], vec![three]]);
        assert!(fits(&p), "{}", said);
        assert_eq!(p.glyphs["a"].layers["Thin"].all_contours()[0].nodes.len(), 9);
        let cubic = run_of(vec![Node::off_cubic(0.0, 180.0), Node::off_cubic(120.0, 300.0)]);
        let (p, said) = run([vec![one.clone()], vec![cubic], vec![one]]);
        assert!(fits(&p), "{}", said);
    }

    #[test]
    fn what_cannot_be_matched_is_left_alone() {
        let square = poly(&[(0.0, 0.0), (0.0, 700.0), (700.0, 700.0), (700.0, 0.0)]);
        let cross = poly(&[(300.0, 0.0), (300.0, 300.0), (0.0, 300.0), (0.0, 400.0), (300.0, 400.0), (300.0, 700.0), (400.0, 700.0), (400.0, 400.0), (700.0, 400.0), (700.0, 300.0), (400.0, 300.0), (400.0, 0.0)]);
        let (p, said) = run([vec![square.clone()], vec![square.clone()], vec![cross.clone()]]);
        assert!(said.contains("drawn too differently"), "{}", said);
        assert_eq!(*p.glyphs["a"].layers["Black"].all_contours()[0], cross);
        let (_, said) = run([vec![square.clone()], vec![square.clone()], vec![square.clone(), cross]]);
        assert!(said.contains("contour count Regular=1 Black=2"), "{}", said);
        let (_, said) = run([vec![square.clone()], vec![square.clone()], vec![square]]);
        assert!(said.contains("nothing to change"), "{}", said);
    }

    #[test]
    fn components_and_curved_paths_follow() {
        let mut p = FontProject::new("Test");
        let square = poly(&[(0.0, 0.0), (0.0, 700.0), (700.0, 700.0), (700.0, 0.0)]);
        let mut moved = square.clone();
        moved.nodes.rotate_left(1);
        let mut g = Glyph::new("a", None);
        for (m, names, c) in [("Regular", ["x", "y"], &square), ("Black", ["y", "x"], &moved)] {
            let parts = names.iter().map(|n| Element::component(*n, *n, Pt::new(0.0, 0.0)));
            let mut l = GlyphLayer::new(m, 500.0, std::iter::once(Element::outline("o", vec![c.clone()])).chain(parts).collect());
            l.sigma_trajectories.push(SigmaTrajectory { contour_idx: 0, node_idx: 2, ctrl1_delta: Pt::new(1.0, 1.0), ctrl2_delta: None });
            g.layers.insert(m.into(), l);
        }
        let (g, report) = repair(&p, &g, "Regular");
        let l = &g.layers["Black"];
        assert_eq!(l.elements[1].component_ref.as_deref(), Some("x"), "{:?}", report.done);
        assert_eq!(l.all_contours()[0].nodes[l.sigma_trajectories[0].node_idx].pt, moved.nodes[2].pt);
        p.glyphs.insert("a".into(), g);
        assert!(crate::variations::why_incompatible(&p, &p.glyphs["a"]).is_empty());
    }
}
