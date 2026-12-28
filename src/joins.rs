//! Joining letters whose connecting strokes do not meet: every pair of letters that joins is
//! shaped, and the two strokes are measured where one glyph ends and the next begins.

use crate::collisions::{shape, spans, Shape};
use crate::joining::joining_type;
use crate::model::FontProject;
use crate::proof::{ShapeOptions, Shaper, Spot};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// How far on each side of the edge the strokes are followed, in thousandths of the em.
const REACH: f32 = 12.0;

/// Bottom and top of a stroke.
type Stroke = (f32, f32);

/// What is wrong where two strokes meet.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Fault {
    /// The strokes jump from one height or thickness to another.
    Step,
    /// There is no ink between them, at least this wide.
    Gap(f32),
    /// The stroke gets thinner than both, by this much.
    Notch(f32),
}

/// A glyph whose stroke does not meet those of its partners.
#[derive(Debug, Clone, PartialEq)]
pub struct Bad {
    pub glyph: String,
    /// The side its stroke leaves on; otherwise the side the stroke of the letter before enters.
    pub leaves: bool,
    pub fault: Fault,
    pub stroke: Stroke,
    /// The usual stroke of its partners.
    pub usual: Stroke,
    pub partners: Vec<String>,
}

struct Met {
    first: String,
    next: String,
    a: Stroke,
    b: Stroke,
    fault: Option<Fault>,
    /// Whether the ink of each reaches the edge.
    ends: (bool, bool),
}

fn apart(a: Stroke, b: Stroke) -> f32 {
    (a.0 - b.0).abs().max((a.1 - b.1).abs())
}

/// The body of a letter begins at the edge: one side of the stroke goes on, the other opens wide.
fn body(a: Stroke, b: Stroke, room: f32) -> bool {
    let (thin, thick) = ((a.1 - a.0).min(b.1 - b.0), (a.1 - a.0).max(b.1 - b.0));
    (a.0 - b.0).abs().min((a.1 - b.1).abs()) <= room && thick > thin * 1.5
}

#[derive(Default)]
struct MeetScratch {
    all: Vec<Stroke>,
    merged: Vec<Stroke>,
    from: Vec<Stroke>,
    to: Vec<Stroke>,
    alone_r: Vec<Stroke>,
    alone_l: Vec<Stroke>,
}

/// Follow the ink of two neighbours over the edge between them, from right to left.
fn meet(
    right: (&Spot, usize, &Shape),
    left: (&Spot, usize, &Shape),
    edge: f32,
    most: f32,
    room: f32,
    cache: &mut HashMap<(usize, i32), Vec<Stroke>>,
    sc: &mut MeetScratch,
) -> Option<(Stroke, Stroke, Option<Fault>, (bool, bool))> {
    #[inline]
    fn push_ink(
        (g, id, s): (&Spot, usize, &Shape),
        x: f32,
        cache: &mut HashMap<(usize, i32), Vec<Stroke>>,
        dst: &mut Vec<Stroke>,
    ) -> bool {
        let lx = x - g.x;
        let qx = (lx * 16.0).round() as i32;
        let raw = cache.entry((id, qx)).or_insert_with(|| spans(s, qx as f32 / 16.0, true));
        for p in raw.iter() {
            dst.push((p.0 + g.y, p.1 + g.y));
        }
        !raw.is_empty()
    }
    #[inline]
    fn fill_both(
        right: (&Spot, usize, &Shape),
        left: (&Spot, usize, &Shape),
        x: f32,
        cache: &mut HashMap<(usize, i32), Vec<Stroke>>,
        all: &mut Vec<Stroke>,
        out: &mut Vec<Stroke>,
    ) {
        all.clear();
        push_ink(right, x, cache, all);
        push_ink(left, x, cache, all);
        all.sort_by(|a, b| a.0.total_cmp(&b.0));
        out.clear();
        for &s in all.iter() {
            match out.last_mut() {
                Some(l) if s.0 <= l.1 + 0.5 => l.1 = l.1.max(s.1),
                _ => out.push(s),
            }
        }
    }
    sc.alone_r.clear();
    sc.alone_l.clear();
    let ends = (
        push_ink(right, edge + 1.0, cache, &mut sc.alone_r),
        push_ink(left, edge - 1.0, cache, &mut sc.alone_l),
    );
    // Other parts of the letters may cross the line: the strokes are the two that fit best.
    fill_both(right, left, edge + most, cache, &mut sc.all, &mut sc.from);
    fill_both(right, left, edge - most, cache, &mut sc.all, &mut sc.to);
    let pairs = sc.from.iter().flat_map(|a| sc.to.iter().map(move |b| (*a, *b)));
    let (a, b) = pairs.min_by(|p, q| apart(p.0, p.1).total_cmp(&apart(q.0, q.1)))?;
    let (mut now, mut worst, mut notch, mut gap) = (a, (room, a, b), 0.0f32, 0.0f32);
    let mut d = most - 1.0;
    while d >= -most {
        fill_both(right, left, edge + d, cache, &mut sc.all, &mut sc.merged);
        let near = sc.merged.iter().copied().filter(|s| s.0 <= now.1 && now.0 <= s.1).min_by(|p, q| apart(*p, now).total_cmp(&apart(*q, now)));
        match near {
            None => gap += 1.0,
            Some(s) => {
                if apart(s, now) > worst.0 && apart(a, b) > room && !body(s, now, room) {
                    worst = (apart(s, now), now, s);
                }
                notch = notch.max(a.0.min(b.0).max(s.0) - a.0.max(b.0)).max(a.1.min(b.1) - s.1);
                now = s;
            }
        }
        d -= 1.0;
    }
    let fault = if gap > 0.0 {
        Some(Fault::Gap(gap))
    } else if worst.0 > room {
        Some(Fault::Step)
    } else {
        (notch > room).then_some(Fault::Notch(notch))
    };
    let (a, b) = if fault == Some(Fault::Step) { (worst.1, worst.2) } else { (a, b) };
    // Where glyphs overlap, a stroke that is only too high or too low looks thicker: measure each
    // by itself and tell the shift.
    let own = sc.alone_r.iter().flat_map(|p| sc.alone_l.iter().map(move |q| (*p, *q))).min_by(|p, q| apart(p.0, p.1).total_cmp(&apart(q.0, q.1)));
    let shifted = |(p, q): &(Stroke, Stroke)| apart(*p, *q) > room && ((p.1 - p.0) - (q.1 - q.0)).abs() <= room && p.0 < q.1 && q.0 < p.1;
    let (a, b) = own.filter(|o| fault == Some(Fault::Step) && shifted(o)).unwrap_or((a, b));
    Some((a, b, fault, ends))
}

/// Joining letters of the font by script, with right-to-left scripts only.
fn letters(project: &FontProject) -> BTreeMap<&'static str, Vec<char>> {
    let mut out: BTreeMap<&str, Vec<char>> = BTreeMap::new();
    let codes: BTreeSet<u32> = project.glyphs.values().flat_map(|g| g.all_unicodes()).collect();
    for u in codes {
        let script = if u == 0x640 { Some("arab") } else { crate::joining::script_of(u) };
        if let (Some(s), Some('D' | 'R' | 'L' | 'C'), Some(c)) = (script.filter(|s| !matches!(*s, "mong" | "phag")), joining_type(u), char::from_u32(u)) {
            if u != 0x200D {
                out.entry(s).or_default().push(c);
            }
        }
    }
    out
}

fn median(mut v: Vec<f32>) -> f32 {
    v.sort_by(f32::total_cmp);
    v.get(v.len() / 2).copied().unwrap_or(0.0)
}

/// How much two strokes may differ when nothing is said: 4 units of 1000.
pub fn usual_room(project: &FontProject, master: &str) -> f32 {
    project.masters.iter().find(|m| m.name == master).map_or(1000.0, |m| m.metrics.upm) * 0.004
}

/// Every pair of joining letters whose strokes differ by more than `room` in height or
/// thickness, gathered by the glyph that is unlike the others. Also the number of pairs seen.
pub fn find(project: &FontProject, master: &str, room: f32, opt: &ShapeOptions) -> Result<(Vec<Bad>, usize), String> {
    let letters = letters(project);
    if letters.is_empty() {
        return Err("the font has no letters of a right-to-left joining script".into());
    }
    let upm = project.masters.iter().find(|m| m.name == master).map_or(1000.0, |m| m.metrics.upm);
    let shaper = Shaper::new(project, master);
    let marks = shaper.marks();
    let mut scratch = MeetScratch::default();
    let mut name_to_id: HashMap<String, usize> = HashMap::new();
    let mut shapes: Vec<Shape> = Vec::new();
    let mut span_cache: HashMap<(usize, i32), Vec<Stroke>> = HashMap::new();
    let mut seen: BTreeSet<(usize, usize, i32)> = BTreeSet::new();
    let mut met: Vec<Met> = Vec::new();
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1).clamp(1, 8);
    for set in letters.values() {
        let left_chars: Vec<char> = set.iter().copied().filter(|c| matches!(joining_type(*c as u32), Some('D' | 'L' | 'C'))).collect();
        let right_chars: Vec<char> = set.iter().copied().filter(|c| matches!(joining_type(*c as u32), Some('D' | 'R' | 'C'))).collect();
        let chunk_sz = (left_chars.len() + threads - 1) / threads.max(1);
        let shaped_batches: Vec<Vec<(Vec<Spot>, Vec<(usize, usize)>)>> = if threads > 1 && left_chars.len() >= 8 {
            std::thread::scope(|s| {
                let mut handles = Vec::new();
                for chunk in left_chars.chunks(chunk_sz.max(1)) {
                    let shaper_ref = &shaper;
                    let rc = &right_chars;
                    handles.push(s.spawn(move || {
                        let mut batch = Vec::with_capacity(chunk.len());
                        for &a in chunk {
                            let mut text = String::with_capacity(rc.len() * 16);
                            let mut pairs: Vec<(usize, usize)> = Vec::with_capacity(rc.len() * 4);
                            for &b in rc {
                                for (before, after) in [("", ""), ("\u{200d}", ""), ("", "\u{200d}"), ("\u{200d}", "\u{200d}")] {
                                    text += before;
                                    let at = text.len();
                                    text.push(a);
                                    pairs.push((at, text.len()));
                                    text.push(b);
                                    text += after;
                                    text.push(' ');
                                }
                            }
                            let line = shaper_ref.spots(project, master, &text, opt);
                            batch.push((line, pairs));
                        }
                        batch
                    }));
                }
                handles.into_iter().map(|h| h.join().expect("joins shaping worker panicked")).collect()
            })
        } else {
            let mut batch = Vec::with_capacity(left_chars.len());
            for &a in &left_chars {
                let mut text = String::with_capacity(right_chars.len() * 16);
                let mut pairs: Vec<(usize, usize)> = Vec::with_capacity(right_chars.len() * 4);
                for &b in &right_chars {
                    for (before, after) in [("", ""), ("\u{200d}", ""), ("", "\u{200d}"), ("\u{200d}", "\u{200d}")] {
                        text += before;
                        let at = text.len();
                        text.push(a);
                        pairs.push((at, text.len()));
                        text.push(b);
                        text += after;
                        text.push(' ');
                    }
                }
                let line = shaper.spots(project, master, &text, opt);
                batch.push((line, pairs));
            }
            vec![batch]
        };

        for batch in shaped_batches {
            for (line, pairs) in batch {
                let by: HashMap<usize, Vec<usize>> = line.iter().enumerate().fold(HashMap::new(), |mut m, (i, g)| {
                    m.entry(g.cluster).or_insert_with(Vec::new).push(i);
                    m
                });
                let mut ids = Vec::with_capacity(line.len());
                for g in &line {
                    let id = if let Some(&existing) = name_to_id.get(&g.name) {
                        existing
                    } else {
                        let new_id = shapes.len();
                        name_to_id.insert(g.name.clone(), new_id);
                        shapes.push(shape(project, master, &g.name));
                        new_id
                    };
                    ids.push(id);
                }
                let body = |at: usize| {
                    let mut wide = by.get(&at)?.iter().copied().filter(|i| line[*i].width > 0.0 && !marks.contains(&line[*i].name));
                    wide.next().filter(|_| wide.next().is_none())
                };
                for (at, next) in pairs {
                    let (Some(i), Some(j)) = (body(at), body(next)) else { continue };
                    let (first, second) = (&line[i], &line[j]);
                    let (id1, id2) = (ids[i], ids[j]);
                    if !seen.insert((id1, id2, (first.y - second.y).round() as i32)) {
                        continue;
                    }
                    if let Some((a, b, fault, ends)) = meet((first, id1, &shapes[id1]), (second, id2, &shapes[id2]), first.pen, upm * REACH / 1000.0, room, &mut span_cache, &mut scratch) {
                        met.push(Met { first: first.name.clone(), next: second.name.clone(), a, b, fault, ends });
                    }
                }
            }
        }
    }
    let bad = |m: &Met| m.fault.is_some();
    // Who is to blame: the glyph that fits the fewest of its partners.
    let mut score: HashMap<(&str, bool), (usize, usize)> = HashMap::new();
    for m in &met {
        for (name, side) in [(&m.first, true), (&m.next, false)] {
            let s = score.entry((name, side)).or_default();
            s.0 += bad(m) as usize;
            s.1 += 1;
        }
    }
    let part = |name: &str, side: bool| score.get(&(name, side)).map_or(0.0, |s| s.0 as f32 / s.1 as f32);
    let mut by: BTreeMap<(String, bool), Vec<&Met>> = BTreeMap::new();
    for m in met.iter().filter(|m| bad(m)) {
        let first = match (m.fault, m.ends) {
            (Some(Fault::Gap(_)), (false, true)) => true,
            (Some(Fault::Gap(_)), (true, false)) => false,
            _ => part(&m.first, true) >= part(&m.next, false),
        };
        by.entry((if first { &m.first } else { &m.next }.clone(), first)).or_default().push(m);
    }
    let mut out: Vec<Bad> = by
        .into_iter()
        .map(|((glyph, leaves), list)| {
            let mid = |own: bool| {
                let of = |m: &&Met| if leaves == own { m.a } else { m.b };
                (median(list.iter().map(|m| of(m).0).collect()), median(list.iter().map(|m| of(m).1).collect()))
            };
            // The fault most pairs have.
            let kind = |m: &&Met| m.fault.map_or(0, |f| match f { Fault::Step => 1, Fault::Gap(_) => 2, Fault::Notch(_) => 3 });
            let common = (1..4).max_by_key(|k| list.iter().filter(|m| kind(m) == *k).count()).unwrap_or(1);
            let depth = |f: Fault| match f { Fault::Step => 0.0, Fault::Gap(v) | Fault::Notch(v) => v };
            let fault = list.iter().filter(|m| kind(m) == common).filter_map(|m| m.fault).max_by(|a, b| depth(*a).total_cmp(&depth(*b))).unwrap_or(Fault::Step);
            Bad {
                fault,
                stroke: mid(true),
                usual: mid(false),
                partners: list.iter().map(|m| if leaves { m.next.clone() } else { m.first.clone() }).collect::<BTreeSet<_>>().into_iter().collect(),
                glyph,
                leaves,
            }
        })
        .collect();
    let size = |b: &Bad| match b.fault { Fault::Gap(v) => 10_000.0 + v, Fault::Step => apart(b.stroke, b.usual), Fault::Notch(v) => v };
    out.sort_by(|a, b| size(b).total_cmp(&size(a)).then_with(|| b.partners.len().cmp(&a.partners.len())));
    Ok((out, met.len()))
}

/// One line per glyph, the worst first.
pub fn lines(bad: &[Bad], pairs: usize, most: usize) -> Vec<String> {
    let mut out = vec![format!("{pairs} joining pairs seen, {} glyphs do not meet their partners", bad.len())];
    for b in bad.iter().take(most) {
        let side = if b.leaves { "left" } else { "right" };
        let (own, usual) = (b.stroke, b.usual);
        let strokes = format!("{:.0}..{:.0}, partners {:.0}..{:.0}", own.0, own.1, usual.0, usual.1);
        let what = match b.fault {
            Fault::Gap(v) => format!("a gap of {v:.0} or more; stroke {strokes}"),
            Fault::Notch(v) => format!("a notch {v:.0} deep; stroke {strokes}"),
            Fault::Step => format!("stroke {strokes}: bottom {:+.0}, top {:+.0}, thickness {:+.0}", own.0 - usual.0, own.1 - usual.1, (own.1 - own.0) - (usual.1 - usual.0)),
        };
        let some = b.partners.iter().take(4).cloned().collect::<Vec<_>>().join(", ");
        let more = if b.partners.len() > 4 { format!(" and {} more", b.partners.len() - 4) } else { String::new() };
        out.push(format!("{} {side}: {what}; with {some}{more}", b.glyph));
    }
    if bad.len() > most {
        out.push(format!("and {} more", bad.len() - most));
    }
    out
}

/// A line for the release checks; nothing when no letters join or all of them meet.
pub fn check(project: &FontProject) -> Option<String> {
    let master = project.default_master_name();
    let (bad, _) = find(project, &master, usual_room(project, &master), &ShapeOptions::default()).ok()?;
    let shown: Vec<String> = bad.iter().take(6).map(|b| format!("{} {}", b.glyph, if b.leaves { "left" } else { "right" })).collect();
    let more = if bad.len() > 6 { format!(" and {} more", bad.len() - 6) } else { String::new() };
    (!bad.is_empty()).then(|| format!("joining strokes do not meet: {}{more}: see `joins`", shown.join(", ")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Contour, Element, Glyph, GlyphLayer};

    fn rect(x: f32, y: f32, w: f32, h: f32) -> Contour {
        Contour::rect(x, y, x + w, y + h)
    }

    /// Beh and alef with straight strokes: the exit of the first and the entry of the others.
    fn font(exit: (f32, f32, f32), entry: (f32, f32, f32)) -> FontProject {
        let mut p = FontProject::new("Join");
        let mut add = |name: &str, u: Option<u32>, rects: Vec<Contour>| {
            let mut g = Glyph::new(name, u);
            g.layers.insert("Regular".into(), GlyphLayer::new("Regular", 400.0, vec![Element::outline("o", rects)]));
            p.glyphs.insert(name.into(), g);
        };
        // x, y, width, height; the exit is on the left edge.
        let out = || rect(exit.0, exit.1, 200.0 - exit.0, exit.2);
        let into = || rect(200.0, entry.1, 200.0 + entry.0, entry.2);
        add("beh-ar", Some(0x628), vec![rect(50.0, 0.0, 300.0, 300.0)]);
        add("beh-ar.init", None, vec![out(), rect(180.0, 0.0, 180.0, 300.0)]);
        add("beh-ar.medi", None, vec![out(), into()]);
        add("beh-ar.fina", None, vec![into(), rect(20.0, 0.0, 200.0, 300.0)]);
        add("alef-ar", Some(0x627), vec![rect(100.0, 0.0, 80.0, 700.0)]);
        add("alef-ar.fina", None, vec![rect(200.0, 0.0, 200.0, 80.0), rect(180.0, 0.0, 80.0, 700.0)]);
        crate::joining::build(&mut p).unwrap();
        p
    }

    fn found(p: &FontProject) -> Vec<Bad> {
        find(p, "Regular", 4.0, &ShapeOptions::default()).unwrap().0
    }

    #[test]
    fn strokes_that_meet_are_left_alone() {
        assert_eq!(found(&font((0.0, 0.0, 80.0), (0.0, 0.0, 80.0))), []);
        // A stroke that ends early is met by one that goes past the edge.
        let bad = found(&font((8.0, 0.0, 80.0), (10.0, 0.0, 80.0)));
        assert!(bad.iter().all(|b| b.partners == ["alef-ar.fina"]), "{bad:?}");
        assert!(check(&font((0.0, 0.0, 80.0), (0.0, 0.0, 80.0))).is_none());
    }

    #[test]
    fn height_thickness_and_gaps_are_named() {
        // Every exit is 10 higher than every entry.
        let bad = found(&font((0.0, 10.0, 80.0), (0.0, 0.0, 80.0)));
        let init = bad.iter().find(|b| b.glyph == "beh-ar.init" && b.leaves).expect("the first form");
        assert_eq!((init.fault, init.stroke, init.usual), (Fault::Step, (10.0, 90.0), (0.0, 80.0)));
        // The same when the glyphs overlap: a shift, not a thicker stroke.
        let bad = found(&font((-20.0, 10.0, 80.0), (20.0, 0.0, 80.0)));
        let init = bad.iter().find(|b| b.glyph == "beh-ar.init" && b.leaves).expect("the first form");
        assert_eq!((init.fault, init.stroke, init.usual), (Fault::Step, (10.0, 90.0), (0.0, 80.0)));
        // Only the entries of beh are thinner; alef fits, so beh is to blame.
        let bad = found(&font((0.0, 0.0, 80.0), (0.0, 0.0, 70.0)));
        assert!(!bad.is_empty() && bad.iter().all(|b| b.glyph.starts_with("beh-ar") && !b.leaves), "{bad:?}");
        let bad = found(&font((6.0, 0.0, 80.0), (0.0, 0.0, 80.0)));
        assert!(!bad.is_empty() && bad.iter().all(|b| b.leaves && matches!(b.fault, Fault::Gap(g) if (5.0..8.0).contains(&g))), "{bad:?}");
        let p = font((6.0, 0.0, 80.0), (0.0, 0.0, 80.0));
        assert!(crate::checks::check(&p).iter().any(|l| l.contains("joining strokes do not meet") && l.contains("beh-ar.init left")));
        assert!(find(&crate::opentype::seed_demo_project(), "Regular", 4.0, &ShapeOptions::default()).is_err());
    }
}
