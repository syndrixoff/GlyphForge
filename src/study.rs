//! Help for drawing a new design that reads like the right letter: the skeleton of a reference
//! glyph (from a font or a picture), a review of what a drawing lacks against it, how much of an
//! outline was copied, and outlines made from a skeleton that interpolate between masters.

use crate::compare::Reference;
use crate::boolean::Seg;
use crate::geometry::flatten_contour;
use crate::model::{Contour, FontProject, Node, NodeKind, Pt};

/// Grid cells per em.
const CELLS: f32 = 400.0;

/// The line down the middle of one arm of a glyph.
#[derive(Debug, Clone)]
pub struct Bone {
    pub points: Vec<Pt>,
    /// Every cell of it, for measuring.
    pub dense: Vec<Pt>,
    pub width: f32,
    pub closed: bool,
}

#[derive(Debug, Clone)]
pub struct Skeleton {
    pub bones: Vec<Bone>,
    /// Separate pieces of ink.
    pub parts: usize,
    /// Enclosed white areas.
    pub counters: usize,
    pub ends: Vec<Pt>,
    pub junctions: Vec<Pt>,
    /// Box of the ink: left, bottom, right, top.
    pub bounds: (f32, f32, f32, f32),
    /// Usual thickness of the strokes.
    pub width: f32,
}

struct Grid {
    w: usize,
    h: usize,
    on: Vec<bool>,
}

impl Grid {
    fn around(&self, i: usize) -> [usize; 8] {
        let w = self.w;
        // Clockwise from north; the border of the grid is always empty.
        [i - w, i - w + 1, i + 1, i + w + 1, i + w, i + w - 1, i - 1, i - w - 1]
    }

    fn neighbours(&self, i: usize) -> Vec<usize> {
        self.around(i).into_iter().filter(|&j| self.on[j]).collect()
    }

    /// Runs of set cells around a cell: 1 at an end, 3 or more where arms meet.
    fn crossings(&self, i: usize) -> usize {
        let n = self.around(i);
        (0..8).filter(|&k| !self.on[n[k]] && self.on[n[(k + 1) % 8]]).count()
    }

    /// Pieces of cells equal to `value`, joined by edges and, for ink, by corners.
    fn pieces(&self, value: bool) -> usize {
        let mut seen = vec![false; self.on.len()];
        let mut count = 0;
        for start in 0..self.on.len() {
            if seen[start] || self.on[start] != value {
                continue;
            }
            let (mut stack, mut size) = (vec![start], 0usize);
            seen[start] = true;
            while let Some(i) = stack.pop() {
                size += 1;
                let (x, y) = ((i % self.w) as isize, (i / self.w) as isize);
                for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (-1, -1), (1, -1), (-1, 1)].into_iter().take(if value { 8 } else { 4 }) {
                    let (nx, ny) = (x + dx, y + dy);
                    if nx < 0 || ny < 0 || nx >= self.w as isize || ny >= self.h as isize {
                        continue;
                    }
                    let j = ny as usize * self.w + nx as usize;
                    if !seen[j] && self.on[j] == value {
                        seen[j] = true;
                        stack.push(j);
                    }
                }
            }
            // Specks are not counted.
            count += usize::from(size > 6);
        }
        count
    }

    /// Zhang-Suen thinning down to lines one cell wide.
    fn thin(&mut self) {
        let mut live: Vec<usize> = (0..self.on.len()).filter(|&i| self.on[i]).collect();
        loop {
            let mut changed = false;
            for pass in 0..2 {
                let gone: Vec<usize> = live
                    .iter()
                    .copied()
                    .filter(|&i| {
                        let n = self.around(i).map(|j| self.on[j]);
                        let count = n.iter().filter(|v| **v).count();
                        let (north, east, south, west) = (n[0], n[2], n[4], n[6]);
                        let side = if pass == 0 { !(north && east && south) && !(east && south && west) } else { !(north && east && west) && !(north && south && west) };
                        (2..=6).contains(&count) && self.crossings(i) == 1 && side
                    })
                    .collect();
                changed |= !gone.is_empty();
                gone.iter().for_each(|&i| self.on[i] = false);
                live.retain(|&i| self.on[i]);
            }
            if !changed {
                break;
            }
        }
        // Slanted lines are left as stairs. A cell that the line holds together without goes.
        for i in live {
            let n = self.around(i).map(|j| !self.on[j]);
            // Yokoi's connectivity number: 1 where removing the cell cuts nothing.
            let joins: i32 = [0, 2, 4, 6].iter().map(|&k| i32::from(n[k]) - i32::from(n[k] && n[k + 1] && n[(k + 2) % 8])).sum();
            if joins == 1 && self.neighbours(i).len() >= 2 {
                self.on[i] = false;
            }
        }
    }
}

/// Distance of every ink cell to the nearest empty one, in cells.
fn distances(g: &Grid) -> Vec<f32> {
    let mut d: Vec<f32> = g.on.iter().map(|&on| if on { f32::MAX / 2.0 } else { 0.0 }).collect();
    let w = g.w as isize;
    for (order, steps) in [(false, [(-1, 1.0), (-w, 1.0), (-w - 1, 1.414), (-w + 1, 1.414)]), (true, [(1, 1.0), (w, 1.0), (w + 1, 1.414), (w - 1, 1.414)])] {
        let cells: Box<dyn Iterator<Item = usize>> = if order { Box::new((0..d.len()).rev()) } else { Box::new(0..d.len()) };
        for i in cells {
            if !g.on[i] {
                continue;
            }
            for (s, cost) in steps {
                d[i] = d[i].min(d[(i as isize + s) as usize] + cost);
            }
        }
    }
    d
}

/// Ramer-Douglas-Peucker.
fn simplify(p: &[Pt], tol: f32, out: &mut Vec<Pt>) {
    let (a, b) = (p[0], p[p.len() - 1]);
    let chord = b.sub(a);
    let far = (1..p.len().saturating_sub(1))
        .map(|i| {
            let v = p[i].sub(a);
            let off = if chord.len() < 1e-3 { v.len() } else { (v.x * chord.y - v.y * chord.x).abs() / chord.len() };
            (i, off)
        })
        .max_by(|a, b| a.1.total_cmp(&b.1));
    match far {
        Some((i, off)) if off > tol => {
            simplify(&p[..=i], tol, out);
            simplify(&p[i..], tol, out);
        }
        _ => out.push(b),
    }
}

/// Paths of a thinned grid between ends and junctions, as cell numbers.
fn paths(g: &Grid) -> Vec<(Vec<usize>, bool)> {
    let node: Vec<bool> = (0..g.on.len()).map(|i| g.on[i] && (g.crossings(i) != 2 || g.neighbours(i).len() > 3)).collect();
    let mut used = vec![false; g.on.len()];
    let mut out = Vec::new();
    let step = |used: &[bool], from: usize, before: usize| {
        let next = g.neighbours(from);
        // Straight neighbours first, so that stairs are not skipped.
        let straight = |j: &usize| j.abs_diff(from) == 1 || j.abs_diff(from) == g.w;
        next.iter().copied().filter(|&j| j != before && node[j] && j.abs_diff(before) != 1 && j.abs_diff(before) != g.w).find(|_| true).or_else(|| {
            let open = |j: &usize| *j != before && !used[*j] && !node[*j];
            next.iter().copied().find(|j| open(j) && straight(j)).or_else(|| next.iter().copied().find(open))
        })
    };
    for start in (0..g.on.len()).filter(|&i| node[i]) {
        for first in g.neighbours(start) {
            if used[first] || node[first] {
                continue;
            }
            let mut path = vec![start, first];
            used[first] = true;
            let (mut before, mut at) = (start, first);
            while !node[at] {
                let Some(next) = step(&used, at, before) else { break };
                (before, at) = (at, next);
                used[at] |= !node[at];
                path.push(at);
            }
            out.push((path, false));
        }
    }
    // Rings without any node.
    for start in 0..g.on.len() {
        if !g.on[start] || node[start] || used[start] {
            continue;
        }
        let mut path = vec![start];
        used[start] = true;
        let (mut before, mut at) = (start, start);
        while let Some(next) = step(&used, at, before) {
            (before, at) = (at, next);
            used[at] = true;
            path.push(at);
        }
        out.push((path, true));
    }
    out
}

/// Paths without the crumbs that thinning leaves where arms meet, and with the two halves of
/// an arm that nothing else touches put together.
fn joined(g: &Grid, paths: Vec<(Vec<usize>, bool)>, dist: &[f32], cell: f32, at: &dyn Fn(usize) -> Pt) -> Vec<(Vec<usize>, bool)> {
    let long = |p: &[usize]| p.windows(2).map(|w| at(w[0]).dist(at(w[1]))).sum::<f32>();
    let near = |a: usize, b: usize| at(a).dist(at(b)) <= cell * 3.5;
    let mut kept: Vec<(Vec<usize>, bool)> = paths
        .into_iter()
        .filter(|(p, ring)| {
            let thick = p.iter().map(|&i| dist[i]).fold(0.0, f32::max) * cell;
            let loose = g.crossings(p[0]) == 1 || g.crossings(p[p.len() - 1]) == 1;
            *ring || long(p) > if loose { cell * 3.0 } else { thick * 0.9 }
        })
        .collect();
    loop {
        // Ends of open paths that meet: exactly two make one arm.
        let ends: Vec<(usize, bool)> = (0..kept.len()).filter(|&k| !kept[k].1).flat_map(|k| [(k, false), (k, true)]).collect();
        let cell_of = |e: (usize, bool)| if e.1 { kept[e.0].0[kept[e.0].0.len() - 1] } else { kept[e.0].0[0] };
        let pair = ends.iter().find_map(|&a| {
            let meet: Vec<(usize, bool)> = ends.iter().copied().filter(|&b| b != a && near(cell_of(a), cell_of(b))).collect();
            match meet[..] {
                [b] if b.0 != a.0 => Some((a, b)),
                _ => None,
            }
        });
        let Some((a, b)) = pair else { break };
        let mut first = kept[a.0].0.clone();
        if !a.1 {
            first.reverse();
        }
        let mut second = kept[b.0].0.clone();
        if b.1 {
            second.reverse();
        }
        first.extend(second);
        kept[a.0].0 = first;
        kept.remove(b.0);
    }
    // Strokes that cross or touch carry straight on: the two arms most in line become one.
    loop {
        let thick = |p: &[usize], end: bool| dist[p[if end { p.len() - 1 } else { 0 }]] * cell;
        // Which way an arm leaves, looking past the bend that thinning makes at the meeting.
        let away = |p: &[usize], end: bool| {
            let order: Vec<Pt> = if end { p.iter().rev().map(|&i| at(i)).collect() } else { p.iter().map(|&i| at(i)).collect() };
            let w = thick(p, end).max(cell * 3.0);
            let from = order.iter().find(|q| q.dist(order[0]) >= w * 0.8).copied().unwrap_or(order[0]);
            let to = order.iter().find(|q| q.dist(order[0]) >= w * 3.0).copied().unwrap_or(order[order.len() - 1]);
            to.sub(from)
        };
        let mut best: Option<(f32, (usize, bool), (usize, bool))> = None;
        let ends: Vec<(usize, bool)> = (0..kept.len()).filter(|&k| !kept[k].1).flat_map(|k| [(k, false), (k, true)]).collect();
        for (n, &a) in ends.iter().enumerate() {
            for &b in &ends[n + 1..] {
                if a.0 == b.0 {
                    continue;
                }
                let (p, q) = (&kept[a.0].0, &kept[b.0].0);
                let cell_of = |p: &[usize], end: bool| p[if end { p.len() - 1 } else { 0 }];
                let gap = at(cell_of(p, a.1)).dist(at(cell_of(q, b.1)));
                if g.crossings(cell_of(p, a.1)) == 1 || g.crossings(cell_of(q, b.1)) == 1 || gap > (thick(p, a.1).max(thick(q, b.1)) * 2.2).max(cell * 3.5) {
                    continue;
                }
                let (u, v) = (away(p, a.1), away(q, b.1));
                let turn = (u.x * v.x + u.y * v.y) / (u.len() * v.len()).max(1e-3);
                if turn < -0.9 && best.is_none_or(|x| turn < x.0) {
                    best = Some((turn, a, b));
                }
            }
        }
        let Some((_, a, b)) = best else { break };
        let mut first = kept[a.0].0.clone();
        if !a.1 {
            first.reverse();
        }
        let mut second = kept[b.0].0.clone();
        if b.1 {
            second.reverse();
        }
        first.extend(second);
        kept[a.0].0 = first;
        kept.remove(b.0);
    }
    // What is left of a meeting place is no stroke.
    kept.retain(|(p, ring)| *ring || g.crossings(p[0]) == 1 || g.crossings(p[p.len() - 1]) == 1 || long(p) > (p.iter().map(|&i| dist[i]).fold(0.0, f32::max) * cell * 2.4).max(cell * 3.5));
    for p in &mut kept {
        p.1 |= p.0.len() > 8 && near(p.0[0], p.0[p.0.len() - 1]);
    }
    kept.retain(|p| p.0.len() > 2);
    kept
}

/// The skeleton of closed outlines. `upm` sets how fine it is measured.
pub fn skeleton(contours: &[Contour], upm: f32) -> Result<Skeleton, String> {
    let loops: Vec<Vec<Pt>> = contours.iter().filter(|c| c.closed).map(|c| flatten_contour(c, 12)).filter(|p| p.len() > 2).collect();
    let all = || loops.iter().flatten();
    if loops.is_empty() {
        return Err("the glyph has no closed outline".into());
    }
    let bounds = all().fold((f32::MAX, f32::MAX, f32::MIN, f32::MIN), |b, p| (b.0.min(p.x), b.1.min(p.y), b.2.max(p.x), b.3.max(p.y)));
    let cell = upm.max(16.0) / CELLS;
    let (w, h) = (((bounds.2 - bounds.0) / cell) as usize + 5, ((bounds.3 - bounds.1) / cell) as usize + 5);
    if w * h > 4_000_000 {
        return Err("the glyph is too large to measure".into());
    }
    let at = |i: usize| Pt::new(bounds.0 + ((i % w) as f32 - 1.5) * cell, bounds.1 + ((i / w) as f32 - 1.5) * cell);
    let mut grid = Grid { w, h, on: vec![false; w * h] };
    for row in 1..h - 1 {
        let y = at(row * w).y;
        let mut cuts: Vec<(f32, i32)> = Vec::new();
        for l in &loops {
            for k in 0..l.len() {
                let (a, b) = (l[k], l[(k + 1) % l.len()]);
                if (a.y <= y) != (b.y <= y) {
                    cuts.push((a.x + (b.x - a.x) * (y - a.y) / (b.y - a.y), if b.y > a.y { 1 } else { -1 }));
                }
            }
        }
        cuts.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (mut wind, mut k) = (0, 0);
        for col in 1..w - 1 {
            let x = at(col).x;
            while k < cuts.len() && cuts[k].0 <= x {
                wind += cuts[k].1;
                k += 1;
            }
            grid.on[row * w + col] = wind != 0;
        }
    }
    let parts = grid.pieces(true);
    // The white around the glyph is one piece; the rest are counters.
    let counters = grid.pieces(false).saturating_sub(1);
    let dist = distances(&grid);
    grid.thin();
    // Cut short arms that only reach into a corner of the outline.
    for _ in 0..2 {
        for (path, ring) in paths(&grid) {
            let (a, b) = (path[0], path[path.len() - 1]);
            let (ea, eb) = (grid.crossings(a) == 1, grid.crossings(b) == 1);
            let thick = dist[if ea { b } else { a }];
            if !ring && ea != eb && (path.len() as f32) < thick * 1.6 + 2.0 {
                let keep = if ea { b } else { a };
                path.iter().filter(|&&i| i != keep).for_each(|&i| grid.on[i] = false);
            }
        }
        grid.thin();
    }
    let (mut bones, mut ends, mut junctions) = (Vec::new(), Vec::new(), Vec::<Pt>::new());
    let mut widths: Vec<f32> = Vec::new();
    for i in (0..grid.on.len()).filter(|&i| grid.on[i]) {
        match grid.crossings(i) {
            1 => ends.push(at(i)),
            n if n >= 3 && junctions.iter().all(|j| j.dist(at(i)) > dist[i] * cell) => junctions.push(at(i)),
            _ => {}
        }
    }
    for (path, closed) in joined(&grid, paths(&grid), &dist, cell, &at) {
        // The middle half of the arm, away from its ends.
        let mut own: Vec<f32> = path[path.len() / 4..=path.len() * 3 / 4].iter().map(|&i| dist[i]).collect();
        own.sort_by(f32::total_cmp);
        let width = (own[own.len() / 2] * 2.0 - 1.0).max(1.0) * cell;
        widths.extend(path.iter().map(|&i| (dist[i] * 2.0 - 1.0).max(1.0) * cell));
        let dense: Vec<Pt> = path.iter().map(|&i| at(i)).collect();
        let mut points = vec![dense[0]];
        if closed {
            // Two halves, so that the start is not lost.
            let half = dense.len() / 2;
            simplify(&dense[..=half], cell * 3.0, &mut points);
            simplify(&dense[half..], cell * 3.0, &mut points);
        } else {
            simplify(&dense, cell * 2.5, &mut points);
        }
        bones.push(Bone { points, dense, width, closed });
    }
    widths.sort_by(f32::total_cmp);
    let width = widths.get(widths.len() / 2).copied().unwrap_or(cell);
    bones.sort_by(|a, b| b.dense.len().cmp(&a.dense.len()));
    Ok(Skeleton { bones, parts, counters, ends, junctions, bounds, width })
}

/// `M x y L x y`, as `sketch_line` and `draw` take it.
pub fn path_text(b: &Bone) -> String {
    let mut out = String::new();
    for (i, p) in b.points.iter().enumerate() {
        out.push_str(&format!("{}{} {:.0} {:.0}", if i == 0 { "" } else { " " }, if i == 0 { "M" } else { "L" }, p.x, p.y));
    }
    if b.closed {
        out.push_str(" Z");
    }
    out
}

/// Where a point lies in a box, in words.
fn place(p: (f32, f32)) -> &'static str {
    let x = usize::from(p.0 > 0.33) + usize::from(p.0 > 0.67);
    let y = usize::from(p.1 > 0.33) + usize::from(p.1 > 0.67);
    [["bottom left", "bottom", "bottom right"], ["left", "middle", "right"], ["top left", "top", "top right"]][y][x]
}

/// The cells of a skeleton with its box stretched to a square.
fn unit(s: &Skeleton) -> Vec<Vec<(f32, f32)>> {
    let b = s.bounds;
    let size = ((b.2 - b.0).max(1.0), (b.3 - b.1).max(1.0));
    s.bones.iter().map(|bone| bone.dense.iter().map(|p| ((p.x - b.0) / size.0, (p.y - b.1) / size.1)).collect()).collect()
}

/// Arms of `from` that have no like in `to`, and the share of all of `from` that `to` covers.
fn unmatched(from: &[Vec<(f32, f32)>], to: &[Vec<(f32, f32)>]) -> (Vec<String>, f32) {
    let near = |p: (f32, f32)| to.iter().flatten().any(|q| (p.0 - q.0).hypot(p.1 - q.1) < 0.11);
    let (mut lost, mut total, mut found) = (Vec::new(), 0, 0);
    for bone in from {
        let hit: Vec<bool> = bone.iter().map(|&p| near(p)).collect();
        total += hit.len();
        found += hit.iter().filter(|h| **h).count();
        // The longest stretch of the arm that is not there.
        let (mut best, mut start) = ((0, 0), 0);
        for (i, h) in hit.iter().enumerate() {
            if *h {
                start = i + 1;
            } else if i + 1 - start > best.1 {
                best = (start, i + 1 - start);
            }
        }
        if best.1 > 12 && best.1 * 5 > hit.len() {
            let (a, b) = (bone[best.0], bone[best.0 + best.1 - 1]);
            let pc = |p: (f32, f32)| format!("{:.0}%,{:.0}%", p.0 * 100.0, p.1 * 100.0);
            let middle = bone[best.0 + best.1 / 2];
            lost.push(format!("{} (from {} to {})", place(middle), pc(a), pc(b)));
        }
    }
    (lost, if total == 0 { 1.0 } else { found as f32 / total as f32 })
}

/// How a drawing differs from the reference in build, whatever its style and proportions.
#[derive(Debug, Clone)]
pub struct Review {
    /// 100 = the same arms, ends, counters and pieces.
    pub score: u32,
    pub notes: Vec<String>,
}

pub fn review(mine: &Skeleton, theirs: &Skeleton) -> Review {
    let (a, b) = (unit(mine), unit(theirs));
    let (missing, covered) = unmatched(&b, &a);
    let (extra, own) = unmatched(&a, &b);
    let mut notes: Vec<String> = missing.iter().map(|m| format!("missing a stroke at the {}", m)).collect();
    notes.extend(extra.iter().map(|m| format!("extra stroke at the {}", m)));
    let mut penalty = (missing.len() * 12 + extra.len() * 8) as f32;
    for (what, m, t, cost) in [("pieces", mine.parts, theirs.parts, 25), ("closed counters", mine.counters, theirs.counters, 20), ("stroke ends", mine.ends.len(), theirs.ends.len(), 5), ("joins", mine.junctions.len(), theirs.junctions.len(), 3)] {
        if m != t {
            notes.push(format!("{}: {} here, {} in the reference", what, m, t));
            penalty += (m.abs_diff(t) * cost) as f32;
        }
    }
    let ratio = |s: &Skeleton| (s.bounds.2 - s.bounds.0) / (s.bounds.3 - s.bounds.1).max(1.0);
    let (rm, rt) = (ratio(mine), ratio(theirs));
    if rm > rt * 1.25 || rm < rt * 0.8 {
        notes.push(format!("width to height is {:.2}, the reference has {:.2}", rm, rt));
        penalty += 8.0;
    }
    let score = ((covered + own) * 50.0 - penalty).clamp(0.0, 100.0).round() as u32;
    Review { score, notes }
}

/// Share of the outline, in percent, that lies on the reference's outline once both sit at the
/// same left and baseline: how much was traced rather than drawn.
pub fn copied(mine: &[Contour], theirs: &[Contour], upm: f32) -> u32 {
    let walk = |cs: &[Contour]| {
        let mut out: Vec<Pt> = Vec::new();
        for c in cs {
            let p = flatten_contour(c, 12);
            for k in 0..p.len() {
                let (a, b) = (p[k], p[(k + 1) % p.len()]);
                let n = (a.dist(b) / (upm / 200.0)).ceil().max(1.0) as usize;
                out.extend((0..n).map(|i| a.lerp(b, i as f32 / n as f32)));
            }
        }
        let left = out.iter().map(|p| p.x).fold(f32::MAX, f32::min);
        out.iter_mut().for_each(|p| p.x -= left);
        out
    };
    let (a, b) = (walk(mine), walk(theirs));
    if a.is_empty() || b.is_empty() {
        return 0;
    }
    let tol = upm / 400.0;
    let on = a.iter().filter(|p| b.iter().any(|q| (p.x - q.x).abs() <= tol * 2.0 && (p.y - q.y).abs() <= tol * 2.0 && p.dist(*q) <= tol * 1.5)).count();
    (on * 100 / a.len()) as u32
}

/// Closed outlines of a glyph, components filled in.
pub fn outlines(project: &FontProject, glyph: &str, master: &str) -> Vec<Contour> {
    let Some(layer) = crate::instances::layer_at(project, glyph, master) else { return Vec::new() };
    crate::ttf_compiler::resolved_layer_contours(project, &layer, master, 0).into_iter().filter(|c| c.closed).collect()
}

/// A glyph name for what was asked: a name of the font, one character, or `U+0E04`.
pub fn find_glyph(project: &FontProject, what: &str) -> Option<String> {
    if project.glyphs.contains_key(what) {
        return Some(what.to_string());
    }
    let mut chars = what.chars();
    let code = match (chars.next(), chars.next()) {
        (Some(c), None) => c as u32,
        _ => u32::from_str_radix(what.strip_prefix("U+")?, 16).ok()?,
    };
    project.glyphs.iter().find(|(_, g)| g.all_unicodes().contains(&code)).map(|(n, _)| n.clone())
}

/// Review one glyph of the open font against its partner; also how much of it was copied.
pub fn review_glyph(mine: &FontProject, glyph: &str, master: &str, reference: &Reference) -> Result<(Review, u32), String> {
    let layer = reference.layer(mine, glyph, master).ok_or("not in the reference")?;
    let upm = mine.masters.iter().find(|m| m.name == master).map_or(1000.0, |m| m.metrics.upm);
    let theirs: Vec<Contour> = layer.all_contours().into_iter().cloned().collect();
    let own = outlines(mine, glyph, master);
    if theirs.is_empty() {
        return Err("the reference glyph is empty".into());
    }
    if own.is_empty() {
        return Ok((Review { score: 0, notes: vec!["not drawn yet".into()] }, 0));
    }
    Ok((review(&skeleton(&own, upm)?, &skeleton(&theirs, upm)?), copied(&own, &theirs, upm)))
}

// ----------------------------------------------------------------------------
// From a skeleton to outlines
// ----------------------------------------------------------------------------

/// Where two offset sides meet at a join.
fn miter(p: Pt, a: Pt, b: Pt, half: f32) -> Pt {
    let (na, nb) = (Pt::new(-a.y, a.x), Pt::new(-b.y, b.x));
    let sum = na.add(nb);
    let dot = 1.0 + na.x * nb.x + na.y * nb.y;
    // The point of a very sharp turn is cut short. Inside the turn the sides have to meet, or the
    // strokes would lean.
    let inside = (a.x * b.y - a.y * b.x) * half > 0.0;
    p.add(sum.scale(half / dot.max(if inside { 0.08 } else { 0.35 })))
}

/// Start direction, end direction and control points of a segment as a cubic or a line.
fn controls(s: &Seg) -> (Vec<Pt>, Pt, Pt) {
    let p = |q: (f64, f64)| Pt::new(q.0 as f32, q.1 as f32);
    let pts = match *s {
        Seg::Line(a, b) => vec![p(a), p(b)],
        Seg::Quad(a, q, b) => {
            let (a, q, b) = (p(a), p(q), p(b));
            vec![a, a.lerp(q, 2.0 / 3.0), b.lerp(q, 2.0 / 3.0), b]
        }
        Seg::Cubic(a, b, c, d) => vec![p(a), p(b), p(c), p(d)],
    };
    let dir = |from: Pt, rest: &[Pt]| rest.iter().map(|q| q.sub(from)).find(|d| d.len() > 1e-3).map_or(Pt::new(1.0, 0.0), |d| d.norm());
    let start = dir(pts[0], &pts[1..]);
    let back: Vec<Pt> = pts.iter().rev().copied().collect();
    let end = dir(back[0], &back[1..]).scale(-1.0);
    (pts, start, end)
}

/// One side of a line: the start point, then the nodes of each segment. With `round`, the outer
/// side of a corner is an arc instead of a point.
fn side(segs: &[(Vec<Pt>, Pt, Pt)], half: f32, closed: bool, round: bool) -> Vec<Node> {
    let n = segs.len();
    let node = |p: Pt, kind| Node { kind, ..Node::on(p.x.round(), p.y.round(), NodeKind::Corner) };
    // Where the segment before joint i ends, where the one after it starts, and what lies between.
    let joint = |i: usize| {
        let p = if i < n { segs[i].0[0] } else { *segs[n - 1].0.last().unwrap_or(&segs[0].0[0]) };
        let before = if i == 0 { closed.then(|| segs[n - 1].2) } else { Some(segs[i - 1].2) };
        let after = if i < n { Some(segs[i].1) } else { closed.then(|| segs[0].1) };
        let (a, b) = (before.or(after).unwrap_or(Pt::new(1.0, 0.0)), after.or(before).unwrap_or(Pt::new(1.0, 0.0)));
        let dot = a.x * b.x + a.y * b.y;
        if round && dot <= 0.98 && (a.x * b.y - a.y * b.x) * half < 0.0 {
            let (from, to) = (p.add(Pt::new(-a.y, a.x).scale(half)), p.add(Pt::new(-b.y, b.x).scale(half)));
            let reach = half.abs() * 4.0 / 3.0 * (dot.clamp(-1.0, 1.0).acos() / 4.0).tan();
            let handles = [from.add(a.scale(reach)), to.add(b.scale(-reach))].map(|h| node(h, NodeKind::OffCurveCubic));
            let [h1, h2] = handles;
            return (from, to, NodeKind::Smooth, vec![h1, h2, node(to, NodeKind::Smooth)]);
        }
        let at = miter(p, a, b, half);
        (at, at, if dot > 0.98 { NodeKind::Smooth } else { NodeKind::Corner }, Vec::new())
    };
    let (first, _, kind, arc) = joint(0);
    let mut out = vec![node(first, kind)];
    out.extend(arc);
    for (i, (pts, start, end)) in segs.iter().enumerate() {
        let from = joint(i).1;
        let (to, _, kind, arc) = joint(i + 1);
        if pts.len() == 4 {
            // Move the handles with the curve: off the start and end tangents.
            let off = |d: Pt| Pt::new(-d.y * half, d.x * half);
            let k = to.sub(from).len() / pts[3].sub(pts[0]).len().max(1.0);
            let h1 = pts[0].add(off(*start)).add(pts[1].sub(pts[0]).scale(k));
            let h2 = pts[3].add(off(*end)).add(pts[2].sub(pts[3]).scale(k));
            out.push(node(h1, NodeKind::OffCurveCubic));
            out.push(node(h2, NodeKind::OffCurveCubic));
        }
        if i + 1 < n || !closed {
            out.push(node(to, kind));
            out.extend(arc);
        }
    }
    out
}

/// The nodes of a side in the other direction, so that it can follow the first one.
fn backwards(mut nodes: Vec<Node>) -> Vec<Node> {
    nodes.reverse();
    nodes
}

/// Outlines of a stroke `width` wide around `line`. The points depend only on the line, so two
/// widths of one line interpolate. A closed line gives a ring of two contours.
pub fn stroke_outline(line: &Contour, width: f32, round: bool) -> Vec<Contour> {
    let segs: Vec<(Vec<Pt>, Pt, Pt)> = crate::sketch::segments(line).iter().map(controls).collect();
    if segs.is_empty() || width <= 0.0 {
        return Vec::new();
    }
    let half = width / 2.0;
    let left = side(&segs, half, line.closed, round);
    let right = side(&segs, -half, line.closed, round);
    if line.closed {
        // Outer side clockwise, inner side the other way.
        let area = |n: &[Node]| (0..n.len()).map(|i| n[i].pt.x * n[(i + 1) % n.len()].pt.y - n[(i + 1) % n.len()].pt.x * n[i].pt.y).sum::<f32>();
        let (outer, inner) = if area(&left).abs() > area(&right).abs() { (left, right) } else { (right, left) };
        let turn = |n: Vec<Node>, clockwise: bool| if (area(&n) < 0.0) == clockwise { n } else { backwards(n) };
        // A stroke wider than its loop turns the inner side inside out, which would show as a
        // hole. It is drawn together to a point, so the masters keep the same points.
        let mut inner = inner;
        if let Some((x0, y0, x1, y1)) = line.bounds().filter(|b| width >= (b.2 - b.0).min(b.3 - b.1)) {
            inner.iter_mut().for_each(|n| n.pt = Pt::new(((x0 + x1) / 2.0).round(), ((y0 + y1) / 2.0).round()));
        }
        return vec![Contour::new(turn(outer, true), true), Contour::new(turn(inner, false), true)];
    }
    let cap = |from: Pt, to: Pt, out: Pt| {
        // Two handles make half a circle.
        let lift = out.scale(half * 4.0 / 3.0);
        [from.add(lift), to.add(lift)].map(|p| Node { kind: NodeKind::OffCurveCubic, ..Node::on(p.x.round(), p.y.round(), NodeKind::Corner) })
    };
    let (first, last) = (segs[0].1, segs[segs.len() - 1].2);
    let mut nodes = left.clone();
    if round {
        nodes.extend(cap(left[left.len() - 1].pt, right[right.len() - 1].pt, last));
    }
    nodes.extend(backwards(right.clone()));
    if round {
        nodes.extend(cap(right[0].pt, left[0].pt, first.scale(-1.0)));
    }
    vec![Contour::new(nodes, true)]
}

// ----------------------------------------------------------------------------
// What Code Mode runs
// ----------------------------------------------------------------------------

/// The outlines to study: from a picture, another font, or the open one.
fn source(project: &FontProject, what: &str, master: &str, from: &str) -> Result<(Vec<Contour>, f32, String), String> {
    let lower = from.to_ascii_lowercase();
    let metrics = project.masters.iter().find(|m| m.name == master).map(|m| m.metrics.clone()).ok_or_else(|| format!("no master named `{}`", master))?;
    if [".png", ".pgm", ".ppm"].iter().any(|e| lower.ends_with(e)) {
        // The picture's ink stands on the baseline and reaches the cap height.
        let bytes = std::fs::read(from).map_err(|e| format!("{}: {}", from, e))?;
        let contours = crate::trace::trace(&crate::trace::read_image(&bytes)?, 0.0, metrics.cap_height, 0.5)?;
        return Ok((contours, metrics.upm, format!("picture {}", from)));
    }
    if from.is_empty() {
        let glyph = find_glyph(project, what).ok_or_else(|| format!("no glyph for `{}`", what))?;
        let width = crate::instances::layer_at(project, &glyph, master).map_or(0.0, |l| l.advance_width);
        return Ok((outlines(project, &glyph, master), metrics.upm, format!("{} (advance {:.0})", glyph, width)));
    }
    let font = Reference::open(from)?;
    // The glyph need not be in the open font yet.
    let name = find_glyph(project, what).and_then(|g| font.glyph_for(project, &g).map(str::to_string)).or_else(|| find_glyph(&font.project, what));
    let name = name.ok_or_else(|| format!("`{}` is not in {}", what, font.name))?;
    let own = font.master_for(project, master);
    let upm = font.project.masters.iter().find(|m| m.name == own).map_or(1000.0, |m| m.metrics.upm);
    let scale = metrics.upm / upm.max(16.0);
    let mut contours = outlines(&font.project, &name, &own);
    contours.iter_mut().flat_map(|c| &mut c.nodes).for_each(|n| n.pt = n.pt.scale(scale));
    let width = crate::instances::layer_at(&font.project, &name, &own).map_or(0.0, |l| l.advance_width * scale);
    Ok((contours, metrics.upm, format!("{} of {} (advance {:.0})", name, font.name, width)))
}

/// The build of a glyph in words and as lines that `draw` takes.
pub fn describe(project: &FontProject, what: &str, master: &str, from: &str) -> Result<Vec<String>, String> {
    let (contours, upm, title) = source(project, what, master, from)?;
    let s = skeleton(&contours, upm)?;
    let b = s.bounds;
    let mut out = vec![format!(
        "{}: ink x {:.0}..{:.0}, y {:.0}..{:.0}; {} piece(s), {} counter(s), {} end(s), {} join(s); stroke about {:.0} (units of this font, {} per em)",
        title, b.0, b.2, b.1, b.3, s.parts, s.counters, s.ends.len(), s.junctions.len(), s.width, upm
    )];
    let list = |p: &[Pt]| p.iter().map(|p| format!("{:.0},{:.0}", p.x, p.y)).collect::<Vec<_>>().join("  ");
    if !s.ends.is_empty() {
        out.push(format!("ends at {}", list(&s.ends)));
    }
    if !s.junctions.is_empty() {
        out.push(format!("joins at {}", list(&s.junctions)));
    }
    out.extend(s.bones.iter().enumerate().map(|(i, bone)| format!("stroke {} (width {:.0}): {}", i + 1, bone.width, path_text(bone))));
    Ok(out)
}

/// Words of a list: names, or the single characters of a word that is no name.
fn items(project: &FontProject, text: &str) -> Vec<String> {
    text.split_whitespace()
        .flat_map(|w| if project.glyphs.contains_key(w) || w.starts_with("U+") { vec![w.to_string()] } else { w.chars().map(String::from).collect() })
        .collect()
}

/// The other letter of the same script that a drawing is built more like than the right one.
/// `known` keeps the reference's skeletons from one glyph to the next.
fn reads_as(mine: &FontProject, glyph: &str, master: &str, font: &Reference, own: u32, known: &mut std::collections::HashMap<String, Option<Skeleton>>) -> Option<(char, u32)> {
    let code = mine.glyphs.get(glyph)?.unicode?;
    let upm = mine.masters.iter().find(|m| m.name == master).map_or(1000.0, |m| m.metrics.upm);
    let drawn = skeleton(&outlines(mine, glyph, master), upm).ok()?;
    let theirs = font.master_for(mine, master);
    let mut best: Option<(char, u32)> = None;
    for (name, g) in &font.project.glyphs {
        let Some(c) = g.unicode.and_then(char::from_u32).filter(|c| c.is_alphabetic() && *c as u32 != code && *c as u32 / 128 == code / 128) else { continue };
        let other = known.entry(name.clone()).or_insert_with(|| skeleton(&outlines(&font.project, name, &theirs), upm).ok());
        let Some(other) = other else { continue };
        let score = review(&drawn, other).score;
        if score > own.saturating_add(8) && best.is_none_or(|b| score > b.1) {
            best = Some((c, score));
        }
    }
    best
}

/// Every glyph asked for against the reference, the furthest off first.
pub fn review_report(project: &FontProject, master: &str, reference: &str, which: &str) -> Result<Vec<String>, String> {
    let font = Reference::open(reference)?;
    let names: Vec<String> = if which.is_empty() || which == "*" {
        project.glyphs.iter().filter(|(n, g)| g.unicode.is_some_and(|u| u > 0x20) && font.glyph_for(project, n).is_some()).map(|(n, _)| n.clone()).collect()
    } else {
        items(project, which).iter().map(|w| find_glyph(project, w).ok_or_else(|| format!("no glyph for `{}`", w))).collect::<Result<_, _>>()?
    };
    if names.len() > 1500 {
        return Err(format!("{} glyphs: name the ones to review, such as review(font, \"a b c\")", names.len()));
    }
    let mut found = Vec::new();
    let mut skipped = 0;
    let mut known = std::collections::HashMap::new();
    for name in &names {
        match review_glyph(project, name, master, &font) {
            Ok((mut r, copied)) => {
                let close = (r.score < 80).then(|| reads_as(project, name, master, &font, r.score, &mut known)).flatten();
                if let Some((letter, score)) = close {
                    r.notes.insert(0, format!("built more like {} (score {}) than the right letter", letter, score));
                }
                found.push((r.score, name.clone(), copied, r.notes));
            }
            Err(_) => skipped += 1,
        }
    }
    found.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    let low = found.iter().filter(|f| f.0 < 80).count();
    let traced = found.iter().filter(|f| f.2 > 60).count();
    let mut out = vec![format!("review against {}: {} glyphs, {} read differently (score under 80), {} mostly traced (over 60% of the outline); {} without outlines", font.name, found.len(), low, traced, skipped)];
    let loops = found.iter().filter(|f| f.3.iter().any(|n| n.contains("0 in the reference"))).count();
    if loops * 2 > found.len() {
        out.push("most drawings have counters where the reference has none: pick a reference of the same style (a looped one for looped letters)".into());
    }
    out.extend(found.into_iter().take(80).map(|(score, name, copied, notes)| {
        let letter = project.glyphs.get(&name).and_then(|g| g.unicode).and_then(char::from_u32).map_or(String::new(), |c| format!("{} ", c));
        format!("{}{}: score {}, {}% copied{}{}", letter, name, score, copied, if notes.is_empty() { "" } else { " - " }, notes.join("; "))
    }));
    Ok(out)
}

/// Make the outlines of a glyph from strokes, in every master at that master's width.
pub fn draw(project: &mut FontProject, glyph: &str, strokes: &str, widths: &str, round: bool, only: Option<&str>) -> Result<String, String> {
    let name = find_glyph(project, glyph).ok_or_else(|| format!("no glyph for `{}`: add it first with action(\"new_glyph\", \"name width\")", glyph))?;
    let lines: Vec<Contour> = strokes
        .split(';')
        .filter(|s| !s.trim().is_empty())
        .map(|s| crate::contour_ops::parse_path(s.trim()).and_then(|mut c| c.pop().ok_or_else(|| format!("no line in `{}`", s))))
        .collect::<Result<_, _>>()?;
    if lines.is_empty() {
        return Err("draw needs strokes such as \"M 100 0 L 100 700; M 100 350 L 400 350\"".into());
    }
    let all: Vec<String> = project.masters.iter().filter(|m| !m.partial).map(|m| m.name.clone()).collect();
    let masters = match only {
        Some(one) => vec![all.iter().find(|m| *m == one).cloned().ok_or_else(|| format!("no master named `{}`; the font has: {}", one, all.join(", ")))?],
        None => all,
    };
    let words: Vec<&str> = widths.split([',', ' ']).filter(|w| !w.is_empty()).collect();
    let mut used = Vec::new();
    for master in &masters {
        let named = words.iter().find_map(|w| w.split_once('=').filter(|(n, _)| n.replace('_', " ") == *master).map(|x| x.1));
        let plain = words.iter().find(|w| !w.contains('='));
        let value = named.or(plain.copied()).and_then(|v| v.parse::<f32>().ok()).filter(|v| *v > 0.0);
        used.push((master.clone(), value.ok_or_else(|| format!("draw: no width for master `{}`; give one number or {}", master, masters.iter().map(|m| format!("{}=90", m.replace(' ', "_"))).collect::<Vec<_>>().join(" ")))?));
    }
    let upm = project.masters.first().map_or(1000.0, |m| m.metrics.upm);
    let g = project.glyphs.get_mut(&name).ok_or("no such glyph")?;
    for (master, width) in &used {
        let layer = g.layers.entry(master.clone()).or_insert_with(|| crate::model::GlyphLayer::new(master.clone(), upm * 0.6, Vec::new()));
        let shapes: Vec<Contour> = lines.iter().flat_map(|l| stroke_outline(l, *width, round)).collect();
        // A glyph drawn before keeps its side bearings.
        let kept = layer.bounds().map(|b| (b.0, layer.advance_width - b.2));
        layer.elements = vec![crate::model::Element::outline("Drawn", shapes)];
        layer.sketch = lines.iter().map(|l| crate::model::Stroke { line: l.clone(), width: *width }).collect();
        // A new glyph gets even room on both sides.
        if let Some(b) = layer.bounds() {
            let even = (upm * 0.06).round();
            let (left, right) = kept.unwrap_or((even, even));
            let shift = (left - b.0).round();
            layer.elements.iter_mut().flat_map(|e| &mut e.contours).flat_map(|c| &mut c.nodes).for_each(|n| n.pt.x += shift);
            layer.sketch.iter_mut().flat_map(|s| &mut s.line.nodes).for_each(|n| n.pt.x += shift);
            layer.advance_width = (b.2 - b.0 + left + right).round();
        }
    }
    let mut said = format!("drew {} from {} stroke(s): {}", name, lines.len(), used.iter().map(|(m, w)| format!("{} at {:.0}", m, w)).collect::<Vec<_>>().join(", "));
    // Heavy strokes fill counters. A hairline shows how many the lines enclose.
    let counters = |width: f32| {
        let shapes: Vec<Contour> = lines.iter().flat_map(|l| stroke_outline(l, width, round)).collect();
        skeleton(&shapes, upm).map_or(0, |s| s.counters)
    };
    let enclosed = counters(upm * 0.01);
    for (master, width) in &used {
        let open = counters(*width);
        if open < enclosed {
            said.push_str(&format!("\nwarning: {} closes {} of {} counter(s). Give it less width, or draw it with its own lines: draw(glyph, strokes, width, caps, \"{}\")", master, enclosed - open, enclosed, master));
        } else if counters(*width * 1.25) < open {
            said.push_str(&format!("\nwarning: a counter nearly closes in {}: a quarter more width fills it", master));
        }
    }
    let layers: Vec<&crate::model::GlyphLayer> = project.glyphs.get(&name).map_or_else(Vec::new, |g| g.layers.values().collect());
    if layers.windows(2).any(|w| !crate::variations::can_interpolate(w[0], w[1])) {
        said.push_str("\nwarning: the masters no longer interpolate: give every master lines with the same segments");
    }
    Ok(said)
}

// ----------------------------------------------------------------------------
// The look of a reference without its lines
// ----------------------------------------------------------------------------

/// Strokes standing, lying and slanting.
const WAYS: [&str; 3] = ["upright", "level", "slanting"];

fn way(d: Pt) -> usize {
    if d.y.abs() > d.x.abs() * 2.0 { 0 } else if d.x.abs() > d.y.abs() * 2.0 { 1 } else { 2 }
}

fn median(v: &mut [f32]) -> Option<f32> {
    v.sort_by(f32::total_cmp);
    v.get(v.len() / 2).copied()
}

/// The thickness of upright, level and slanting strokes, measured away from ends and joins.
fn thickness(s: &Skeleton, loops: &[Vec<Pt>]) -> [Vec<f32>; 3] {
    let mut out: [Vec<f32>; 3] = Default::default();
    let to_outline = |p: Pt| {
        let edges = loops.iter().flat_map(|l| (0..l.len()).map(move |k| (l[k], l[(k + 1) % l.len()])));
        edges.map(|(a, b)| {
            let v = b.sub(a);
            let t = ((p.x - a.x) * v.x + (p.y - a.y) * v.y) / (v.x * v.x + v.y * v.y).max(1e-6);
            p.dist(a.lerp(b, t.clamp(0.0, 1.0)))
        })
        .fold(f32::MAX, f32::min)
    };
    for bone in &s.bones {
        let n = bone.dense.len();
        for i in (4..n.saturating_sub(4)).step_by(3) {
            let p = bone.dense[i];
            if s.ends.iter().chain(&s.junctions).all(|q| q.dist(p) > s.width) {
                out[way(bone.dense[i + 4].sub(bone.dense[i - 4]))].push(to_outline(p) * 2.0);
            }
        }
    }
    out
}

/// Places in words, each with how many there are.
fn places(points: impl Iterator<Item = (f32, f32)>) -> String {
    let mut found: Vec<(&str, usize)> = Vec::new();
    for p in points {
        let name = place(p);
        match found.iter_mut().find(|f| f.0 == name) {
            Some(f) => f.1 += 1,
            None => found.push((name, 1)),
        }
    }
    if found.is_empty() {
        return "none".into();
    }
    found.iter().map(|(n, c)| if *c > 1 { format!("{} {}", c, n) } else { n.to_string() }).collect::<Vec<_>>().join(", ")
}

fn inside(p: Pt, l: &[Pt]) -> bool {
    (0..l.len()).filter(|&k| {
        let (a, b) = (l[k], l[(k + 1) % l.len()]);
        (a.y <= p.y) != (b.y <= p.y) && a.x + (b.x - a.x) * (p.y - a.y) / (b.y - a.y) > p.x
    })
    .count() % 2 == 1
}

/// How letters of another font are built and weighted, in words and ratios only: there are no
/// coordinates or lines in it to trace.
pub fn anatomy(project: &FontProject, master: &str, reference: &str, which: &str) -> Result<Vec<String>, String> {
    let font = Reference::open(reference)?;
    let own = font.master_for(project, master);
    let m = font.project.masters.iter().find(|m| m.name == own).map(|m| m.metrics.clone()).ok_or("the reference has no master")?;
    let names = items(&font.project, which);
    if names.is_empty() || names.len() > 40 {
        return Err("anatomy(reference, letters): name 1 to 40 letters, such as \"n o e\"".into());
    }
    let em = m.upm.max(16.0);
    let pc = |v: f32| format!("{:.0}%", v * 100.0);
    let mut out = vec![format!("{}, master {}. Heights: cap {}, x {} of the em", font.name, own, pc(m.cap_height / em), pc(m.x_height / em))];
    let (mut all, mut curved_all) = (<[Vec<f32>; 3]>::default(), Vec::new());
    for what in &names {
        let name = find_glyph(project, what).and_then(|g| font.glyph_for(project, &g).map(str::to_string)).or_else(|| find_glyph(&font.project, what));
        let name = name.ok_or_else(|| format!("`{}` is not in {}", what, font.name))?;
        let contours = outlines(&font.project, &name, &own);
        let Ok(s) = skeleton(&contours, em) else {
            out.push(format!("{}: no outlines", what));
            continue;
        };
        let loops: Vec<Vec<Pt>> = contours.iter().map(|c| flatten_contour(c, 12)).filter(|l| l.len() > 2).collect();
        let b = s.bounds;
        let size = ((b.2 - b.0).max(1.0), (b.3 - b.1).max(1.0));
        let unit = |p: Pt| ((p.x - b.0) / size.0, (p.y - b.1) / size.1);
        let advance = crate::instances::layer_at(&font.project, &name, &own).map_or(size.0, |l| l.advance_width).max(1.0);
        out.push(format!(
            "{}: {} of the em wide, width to height {:.2}; from {} to {} of the em; side room left {} and right {} of the advance",
            what, pc(advance / em), size.0 / size.1, pc(b.1 / em), pc(b.3 / em), pc(b.0 / advance), pc((advance - b.2) / advance)
        ));
        // Share of the outline that is curved.
        let (mut curve, mut total) = (0.0, 0.0);
        for seg in contours.iter().flat_map(|c| crate::sketch::segments(c)) {
            let p = controls(&seg).0;
            let len: f32 = p.windows(2).map(|w| w[0].dist(w[1])).sum();
            total += len;
            curve += if matches!(seg, Seg::Line(..)) { 0.0 } else { len };
        }
        let curved = if total > 0.0 { curve / total } else { 0.0 };
        curved_all.push(curved);
        let mine = thickness(&s, &loops);
        let mut said = Vec::new();
        for (i, v) in mine.iter().enumerate() {
            if let Some(w) = median(&mut v.clone()) {
                said.push(format!("{} {}", WAYS[i], pc(w / em)));
            }
            all[i].extend(v);
        }
        out.push(format!("  stroke thickness (of the em): {}; {} of the outline curved", if said.is_empty() { "too short to measure".into() } else { said.join(", ") }, pc(curved)));
        let mut strokes: Vec<(String, usize)> = Vec::new();
        for bone in &s.bones {
            let p = &bone.points;
            let length: f32 = p.windows(2).map(|w| w[0].dist(w[1])).sum();
            let chord = p[p.len() - 1].sub(p[0]);
            let mid = unit(bone.dense[bone.dense.len() / 2]);
            let kind = if bone.closed { "ring".to_string() } else if chord.len() > length * 0.96 { format!("straight {} stroke, {}", WAYS[way(chord)], place(mid)) } else { format!("curve, {}", place(mid)) };
            match strokes.iter_mut().find(|k| k.0 == kind) {
                Some(k) => k.1 += 1,
                None => strokes.push((kind, 1)),
            }
        }
        out.push(format!("  built of: {}", strokes.iter().map(|(k, n)| if *n > 1 { format!("{} x {}", n, k) } else { k.clone() }).collect::<Vec<_>>().join("; ")));
        out.push(format!("  ends: {}; joins: {}; pieces: {}", places(s.ends.iter().map(|p| unit(*p))), places(s.junctions.iter().map(|p| unit(*p))), s.parts));
        // Holes: loops that lie inside an odd number of others.
        let holes: Vec<String> = loops
            .iter()
            .enumerate()
            .filter(|(i, l)| loops.iter().enumerate().filter(|(k, other)| k != i && inside(l[0], other)).count() % 2 == 1)
            .map(|(_, l)| {
                let area = (0..l.len()).map(|k| l[k].x * l[(k + 1) % l.len()].y - l[(k + 1) % l.len()].x * l[k].y).sum::<f32>().abs() / 2.0;
                let centre = l.iter().fold(Pt::new(0.0, 0.0), |a, p| a.add(*p)).scale(1.0 / l.len() as f32);
                format!("{} ({} of the box)", place(unit(centre)), pc(area / (size.0 * size.1)))
            })
            .collect();
        if !holes.is_empty() {
            out.push(format!("  closed counters: {}", holes.join(", ")));
        }
    }
    let [mut up, mut level, _] = all;
    if let (Some(up), Some(level)) = (median(&mut up), median(&mut level)) {
        out.push(format!("Over these letters: upright strokes {} and level strokes {} of the em, so contrast {:.2}; {} of the outlines curved", pc(up / em), pc(level / em), up / level.max(1.0), pc(curved_all.iter().sum::<f32>() / curved_all.len().max(1) as f32)));
    }
    Ok(out)
}

/// Digits of 3 by 5 dots, for the code points under the cells of a sheet.
const DIGITS: [u16; 17] = [0x7B6F, 0x2C97, 0x73E7, 0x73CF, 0x5BC9, 0x79CF, 0x79EF, 0x7249, 0x7BEF, 0x7BCF, 0x7BED, 0x6BAE, 0x7927, 0x6B6E, 0x79A7, 0x79A4, 0x05D0];

fn label(pixels: &mut [u8], width: usize, x: usize, y: usize, text: &str) {
    for (i, c) in text.chars().enumerate() {
        let bits = DIGITS[c.to_digit(16).map_or(16, |d| d as usize)];
        for k in 0..15 {
            if bits & (1 << (14 - k)) != 0 {
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let at = (y + (k / 3) * 2 + dy) * width + x + i * 8 + (k % 3) * 2 + dx;
                    if let Some(p) = pixels.get_mut(at) {
                        *p = 90;
                    }
                }
            }
        }
    }
}

/// A picture of letters and combinations in every weight: a row for each master and named
/// instance, and beside each cell the reference's in grey when one is given.
pub fn sheet(project: &FontProject, text: &str, marks: &str, reference: &str, px: f32) -> Result<(crate::proof::Image, Vec<String>), String> {
    use crate::proof::{render_lines, ShapeOptions, Shaper};
    let font = if reference.is_empty() { None } else { Some(Reference::open(reference)?) };
    let px = px.clamp(16.0, 300.0);
    let chars = |w: &str| find_glyph(project, w).and_then(|n| project.glyphs.get(&n)).and_then(|g| g.unicode).and_then(char::from_u32).map(String::from);
    let mut cells: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        let base = chars(word).unwrap_or_else(|| word.to_string());
        if marks.trim().is_empty() {
            cells.push(base);
        } else {
            cells.extend(marks.split_whitespace().map(|m| format!("{}{}", base, chars(m).unwrap_or_else(|| m.to_string()))));
        }
    }
    if cells.is_empty() {
        return Err("sheet needs letters, such as sheet(path, \"a b c\")".into());
    }
    // Each row: its name, the font to draw and the master in it.
    let mut rows: Vec<(String, std::borrow::Cow<FontProject>, String, crate::instances::Location)> = Vec::new();
    for m in project.masters.iter().filter(|m| !m.partial) {
        rows.push((m.name.clone(), std::borrow::Cow::Borrowed(project), m.name.clone(), m.location.clone()));
    }
    for (name, at) in project.instances.iter().filter(|i| crate::instances::outside(project, &i.1).is_none()) {
        if !rows.iter().any(|r| r.3 == *at) {
            let one = crate::instances::instantiate(project, at, name)?;
            rows.push((name.clone(), std::borrow::Cow::Owned(one), name.clone(), at.clone()));
        }
    }
    if rows.len() * cells.len() > 1200 {
        return Err(format!("{} rows of {} cells: ask for fewer letters at a time", rows.len(), cells.len()));
    }
    let opt = ShapeOptions::default();
    let mut pictures: Vec<Vec<(crate::proof::Image, f32)>> = Vec::new();
    for (_, own, master, at) in &rows {
        let shaper = Shaper::new(own, master);
        let other = font.as_ref().map(|f| {
            // The reference at the same place, when it can be made there.
            let same = f.project.masters.iter().find(|m| m.name == *master || m.location == *at);
            let (p, m) = match same {
                Some(m) => (std::borrow::Cow::Borrowed(&f.project), m.name.clone()),
                None => crate::instances::instantiate(&f.project, at, "at").map_or_else(|_| (std::borrow::Cow::Borrowed(&f.project), f.project.default_master_name()), |p| (std::borrow::Cow::Owned(p), "at".to_string())),
            };
            let shaper = Shaper::new(&p, &m);
            (p, m, shaper)
        });
        let ascent = |p: &FontProject, m: &str| p.masters.iter().find(|x| x.name == m).map_or(0.8, |x| x.metrics.hhea_values().0 / x.metrics.upm.max(1.0)) * px + (px * 0.25).ceil();
        let mut row = Vec::new();
        for cell in &cells {
            if let Some((p, m, shaper)) = &other {
                let mut img = render_lines(p, m, shaper, std::slice::from_ref(cell), px, &opt)?;
                img.pixels.iter_mut().for_each(|v| *v = 150 + (u16::from(*v) * 105 / 255) as u8);
                row.push((img, ascent(p, m)));
            }
            row.push((render_lines(own, master, &shaper, std::slice::from_ref(cell), px, &opt)?, ascent(own, master)));
        }
        pictures.push(row);
    }
    let per = if font.is_some() { 2 } else { 1 };
    let all = || pictures.iter().flatten();
    let cell_w = all().map(|p| p.0.width).max().unwrap_or(1).max(48);
    let above = all().map(|p| p.1 as usize).max().unwrap_or(0);
    let below = all().map(|p| p.0.height.saturating_sub(p.1 as usize)).max().unwrap_or(0);
    let (row_h, across) = (above + below, (2400 / (cell_w * per)).clamp(1, cells.len()));
    let blocks = cells.len().div_ceil(across);
    let block_h = row_h * rows.len() + 24;
    let (w, h) = (cell_w * per * across, block_h * blocks);
    if w * h > 48_000_000 {
        return Err("the sheet would be too large: fewer letters or a smaller size".into());
    }
    let mut pixels = vec![255u8; w * h];
    for (r, row) in pictures.iter().enumerate() {
        for (i, (img, base)) in row.iter().enumerate() {
            let (cell, half) = (i / per, i % per);
            let left = (cell % across * per + half) * cell_w + (cell_w - img.width.min(cell_w)) / 2;
            let top = cell / across * block_h + r * row_h + above.saturating_sub(*base as usize);
            for y in 0..img.height {
                for x in 0..img.width.min(cell_w) {
                    if let Some(p) = pixels.get_mut((top + y) * w + left + x) {
                        *p = (*p).min(img.pixels[y * img.width + x]);
                    }
                }
            }
        }
    }
    for (i, cell) in cells.iter().enumerate() {
        let (x, y) = (i % across * per * cell_w, i / across * block_h);
        let codes: Vec<String> = cell.chars().map(|c| format!("{:04X}", c as u32)).collect();
        label(&mut pixels, w, x + 6, y + row_h * rows.len() + 6, &codes.join(" "));
        // A thin line between cells.
        (y..(y + block_h).min(h)).for_each(|row| pixels[row * w + x] = 210);
    }
    (0..blocks).for_each(|b| pixels[(b * block_h + block_h - 1) * w..][..w].fill(150));
    let mut notes = vec![
        format!("rows, top to bottom: {}", rows.iter().map(|r| r.0.as_str()).collect::<Vec<_>>().join(", ")),
        format!("{} cells, {} across{}; code points under each", cells.len(), across, if font.is_some() { "; grey = reference, black = yours" } else { "" }),
    ];
    notes.extend(crate::instances::left_out(project));
    Ok((crate::proof::Image { width: w, height: h, pixels, rgba: Vec::new() }, notes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contour_ops::parse_path;

    fn line(path: &str) -> Contour {
        parse_path(path).unwrap().remove(0)
    }

    fn bones(strokes: &[&str]) -> Skeleton {
        let shapes: Vec<Contour> = strokes.iter().flat_map(|s| stroke_outline(&line(s), 80.0, false)).collect();
        skeleton(&shapes, 1000.0).unwrap()
    }

    #[test]
    fn one_master_takes_its_own_lines_and_closing_counters_are_told() {
        let mut p = crate::opentype::seed_demo_project();
        let ring = "M 100 100 L 300 100 L 300 300 L 100 300 Z";
        let said = draw(&mut p, "A", ring, "Thin=20 Regular=40 Black=260", false, None).unwrap();
        assert!(said.contains("warning: Black closes 1 of 1"), "{said}");
        let thin = p.glyphs["A"].layers["Thin"].clone();
        let said = draw(&mut p, "A", "M 100 100 L 600 100 L 600 600 L 100 600 Z", "260", false, Some("Black")).unwrap();
        assert!(!said.contains("closes") && !said.contains("interpolate"), "{said}");
        assert_eq!(p.glyphs["A"].layers["Thin"], thin);
        let said = draw(&mut p, "A", "M 0 0 L 0 500", "90", false, Some("Black")).unwrap();
        assert!(said.contains("no longer interpolate"), "{said}");
    }

    #[test]
    fn crossing_and_slanted_strokes_come_out_whole() {
        for (path, width, strokes) in [("M 0 0 L 500 700; M 0 700 L 500 0", 14.0, 2), ("M 0 350 L 600 350; M 300 700 L 300 0", 80.0, 2)] {
            let shapes: Vec<Contour> = path.split(';').flat_map(|p| stroke_outline(&crate::contour_ops::parse_path(p.trim()).unwrap()[0], width, false)).collect();
            let s = skeleton(&shapes, 2000.0).unwrap();
            assert_eq!((s.bones.len(), s.ends.len()), (strokes, 4), "{path}");
        }
    }

    #[test]
    fn rounded_corners_match_between_weights_and_bearings_are_kept() {
        let mut p = crate::opentype::seed_demo_project();
        let home = p.default_master_name();
        let before = p.glyphs["A"].layers[&home].clone();
        let (lsb, rsb) = (before.lsb(), before.rsb());
        draw(&mut p, "A", "M 100 0 L 300 700 L 500 0", "40", true, None).unwrap();
        let layer = &p.glyphs["A"].layers[&home];
        assert!((layer.lsb() - lsb).abs() < 1.5 && (layer.rsb() - rsb).abs() < 1.5);
        let line = crate::contour_ops::parse_path("M 100 0 L 300 700 L 500 0").unwrap();
        let count = |w: f32, round: bool| stroke_outline(&line[0], w, round)[0].nodes.len();
        assert_eq!(count(40.0, true), count(160.0, true));
        // Two round ends add four handles; the outer corner adds an arc.
        assert_eq!(count(40.0, true), count(40.0, false) + 4 + 3);
    }

    #[test]
    fn anatomy_describes_without_coordinates() {
        let p = crate::opentype::seed_demo_project();
        let path = std::env::temp_dir().join(format!("gf-anatomy-{}.gforge", std::process::id()));
        crate::project_io::save_project(&p, &path).unwrap();
        let said = anatomy(&p, "Regular", path.to_str().unwrap(), "A O").unwrap().join("\n");
        let _ = std::fs::remove_file(&path);
        assert!(said.contains("upright") && said.contains("closed counters"), "{said}");
        // No paths or points that could be drawn from.
        assert!(!said.contains("M ") && !said.contains(" L "), "{said}");
    }

    #[test]
    fn a_letter_without_one_of_its_strokes_is_caught() {
        // An arch, and the same arch with an arm from its left stem to the middle.
        let arch = "M 100 0 L 100 500 L 450 500 L 450 0";
        let plain = bones(&[arch]);
        let barred = bones(&[arch, "M 100 250 L 300 250"]);
        assert_eq!((plain.ends.len(), plain.junctions.len(), plain.counters), (2, 0, 0));
        assert_eq!((barred.ends.len(), barred.junctions.len()), (3, 1));
        assert!((plain.width - 80.0).abs() < 8.0, "{}", plain.width);
        let said = review(&plain, &barred);
        assert!(said.notes.iter().any(|n| n.starts_with("missing a stroke")), "{:?}", said);
        assert_eq!(review(&barred, &barred).score, 100);
        assert!(said.score < 85, "{:?}", said);
        let ring = bones(&["M 100 100 L 400 100 L 400 400 L 100 400 Z"]);
        assert_eq!((ring.counters, ring.parts, ring.ends.len()), (1, 1, 0));
    }

    #[test]
    fn strokes_of_two_widths_interpolate_and_copies_are_measured() {
        for path in ["M 100 0 C 100 300 200 500 400 500 L 600 500", "M 100 100 L 400 100 L 400 400 Z"] {
            let (a, b) = (stroke_outline(&line(path), 30.0, true), stroke_outline(&line(path), 150.0, true));
            let kinds = |c: &[Contour]| c.iter().map(|c| c.nodes.iter().map(|n| n.is_on_curve()).collect::<Vec<_>>()).collect::<Vec<_>>();
            assert_eq!(kinds(&a), kinds(&b), "{}", path);
        }
        let one = stroke_outline(&line("M 100 0 L 100 700"), 80.0, false);
        let other = stroke_outline(&line("M 300 0 L 500 700"), 80.0, false);
        assert_eq!(copied(&one, &one, 1000.0), 100);
        assert!(copied(&one, &other, 1000.0) < 30);
    }
}
