//! Reading the variation tables of a variable TrueType font: `fvar` (axes and named
//! instances), `avar` (axis maps) and `gvar` (per-glyph point deltas, with interpolation of
//! untouched points). The importer uses it to rebuild one master per variation peak.

use crate::gsub::{count_at, fit, note_damage, spend};

fn u16_at(d: &[u8], off: usize) -> usize {
    if off + 2 > d.len() {
        return 0;
    }
    u16::from_be_bytes([d[off], d[off + 1]]) as usize
}

fn u32_at(d: &[u8], off: usize) -> usize {
    if off + 4 > d.len() {
        return 0;
    }
    u32::from_be_bytes([d[off], d[off + 1], d[off + 2], d[off + 3]]) as usize
}

fn f2dot14(d: &[u8], off: usize) -> f32 {
    (u16_at(d, off) as u16 as i16) as f32 / 16384.0
}

fn fixed(d: &[u8], off: usize) -> f32 {
    (u32_at(d, off) as u32 as i32) as f32 / 65536.0
}

/// One `fvar` axis: tag, minimum, default, maximum and its `name` table id.
#[derive(Debug, Clone, PartialEq)]
pub struct FvarAxis {
    pub tag: String,
    pub min: f32,
    pub default: f32,
    pub max: f32,
    pub name_id: u16,
}

/// Axes and named instances (`name` id, user coordinates) of an `fvar` table.
pub fn read_fvar(d: &[u8]) -> (Vec<FvarAxis>, Vec<(u16, Vec<f32>)>) {
    let mut axes = Vec::new();
    let mut instances = Vec::new();
    if d.len() < 16 {
        return (axes, instances);
    }
    let (start, axis_count, axis_size) = (u16_at(d, 4), u16_at(d, 8), u16_at(d, 10));
    let (inst_count, inst_size) = (u16_at(d, 12), u16_at(d, 14));
    for i in 0..axis_count {
        let o = start + i * axis_size;
        if o + 20 > d.len() {
            break;
        }
        axes.push(FvarAxis {
            tag: d[o..o + 4].iter().map(|&b| b as char).collect(),
            min: fixed(d, o + 4),
            default: fixed(d, o + 8),
            max: fixed(d, o + 12),
            name_id: u16_at(d, o + 18) as u16,
        });
    }
    let inst_start = start + axis_count * axis_size;
    // Records of a wrong size would lie on top of each other.
    if axis_size < 20 || inst_size < 4 + axes.len() * 4 {
        axes.truncate(if axis_size < 20 { 0 } else { axes.len() });
        if axis_count > 0 && (inst_count > 0 || axes.is_empty()) {
            note_damage();
        }
        return (axes, instances);
    }
    for i in 0..inst_count {
        let o = inst_start + i * inst_size;
        if o + 4 + axes.len() * 4 > d.len() {
            break;
        }
        instances.push((u16_at(d, o) as u16, (0..axes.len()).map(|a| fixed(d, o + 4 + a * 4)).collect()));
    }
    (axes, instances)
}

/// `avar` segment maps, one per axis, as `(from, to)` pairs in normalized coordinates.
pub fn read_avar(d: &[u8], axis_count: usize) -> Vec<Vec<(f32, f32)>> {
    let mut maps = vec![Vec::new(); axis_count];
    if d.len() < 8 || !matches!(u16_at(d, 0), 1 | 2) {
        return maps;
    }
    let mut p = 8;
    for map in maps.iter_mut().take(u16_at(d, 6)) {
        let n = count_at(d, p, 4);
        p += 2;
        for _ in 0..n {
            map.push((f2dot14(d, p), f2dot14(d, p + 2)));
            p += 4;
        }
        // An identity map says nothing: keep only real ones.
        if map.iter().all(|(a, b)| (a - b).abs() < 1e-4) {
            map.clear();
        }
    }
    maps
}

/// `avar` version 2: axes that move each other. The table is kept as read, with the axes it
/// belongs to, because its numbers only mean something on those.
#[derive(Debug, Clone, PartialEq)]
pub struct Avar2 {
    /// Tag, minimum, default and maximum of every axis.
    pub axes: Vec<(String, f32, f32, f32)>,
    pub table: Vec<u8>,
}

impl Avar2 {
    /// `None` for version 1, and for a table without a readable variation store.
    pub fn read(d: &[u8], axes: &[crate::model::DesignAxis]) -> Option<Self> {
        Self { axes: axes.iter().map(|a| (a.tag.clone(), a.min, a.default, a.max)).collect(), table: d.to_vec() }.checked()
    }

    pub fn checked(self) -> Option<Self> {
        let (_, store) = self.offsets()?;
        VarStore::new(self.table.get(store..)?, &vec![0.0; self.axes.len()])?;
        Some(self)
    }

    /// Where the index map (0 = none) and the variation store are.
    fn offsets(&self) -> Option<(usize, usize)> {
        let d = &self.table;
        if u16_at(d, 0) != 2 || u16_at(d, 6) != self.axes.len() {
            return None;
        }
        let end = (0..self.axes.len()).fold(8, |p, _| p + 2 + u16_at(d, p) * 4);
        let (map, store) = (u32_at(d, end), u32_at(d, end + 4));
        (store > 0).then_some((map, store))
    }

    /// Whether the axes and their maps are still those of the table.
    pub fn fits(&self, axes: &[crate::model::DesignAxis], maps: &std::collections::BTreeMap<String, Vec<(f32, f32)>>) -> bool {
        self.axes.len() == axes.len()
            && self.axes.iter().zip(axes).all(|(k, a)| k.0 == a.tag && (k.1, k.2, k.3) == (a.min, a.default, a.max))
            && read_avar(&self.table, axes.len()).iter().zip(axes).all(|(m, a)| maps.get(&a.tag).map_or(&[][..], |v| v) == &m[..])
    }

    /// Normalized coordinates, after the maps of version 1, to the final ones.
    pub fn apply(&self, at: &[f32]) -> Vec<f32> {
        let d = &self.table;
        let Some((map, store)) = self.offsets().and_then(|(m, s)| Some((m, VarStore::new(d.get(s..)?, at)?))) else { return at.to_vec() };
        at.iter()
            .enumerate()
            .map(|(i, v)| {
                let (outer, inner) = if map == 0 { (0, i) } else { map_index(d, map, i) };
                (v + store.delta(outer, inner).round() / 16384.0).clamp(-1.0, 1.0)
            })
            .collect()
    }
}

/// Piecewise-linear map through `(from, to)` pairs; `inverse` swaps the direction.
pub fn apply_map(map: &[(f32, f32)], v: f32, inverse: bool) -> f32 {
    if map.len() < 2 {
        return v;
    }
    let pt = |i: usize| if inverse { (map[i].1, map[i].0) } else { map[i] };
    if v <= pt(0).0 {
        return pt(0).1;
    }
    for i in 1..map.len() {
        let (a, b) = (pt(i - 1), pt(i));
        if v <= b.0 {
            return if (b.0 - a.0).abs() < 1e-9 { b.1 } else { a.1 + (v - a.0) / (b.0 - a.0) * (b.1 - a.1) };
        }
    }
    pt(map.len() - 1).1
}

/// An `ItemVariationStore` evaluated at one normalized location.
pub struct VarStore<'a> {
    d: &'a [u8],
    scalars: Vec<f32>,
}

impl<'a> VarStore<'a> {
    pub fn new(d: &'a [u8], loc: &[f32]) -> Option<Self> {
        let list = u32_at(d, 2);
        let (axes, regions) = (u16_at(d, list), u16_at(d, list + 2));
        if u16_at(d, 0) != 1 || axes != loc.len() || list + 4 + regions * axes * 6 > d.len() {
            return None;
        }
        let scalars = (0..regions)
            .map(|r| {
                let support: Vec<(f32, f32, f32)> = (0..axes)
                    .map(|a| {
                        let o = list + 4 + (r * axes + a) * 6;
                        (f2dot14(d, o), f2dot14(d, o + 2), f2dot14(d, o + 4))
                    })
                    .collect();
                crate::ttf_compiler::support_scalar(loc, &support)
            })
            .collect();
        Some(Self { d, scalars })
    }

    pub fn delta(&self, outer: usize, inner: usize) -> f32 {
        let d = self.d;
        if outer >= u16_at(d, 6) {
            return 0.0;
        }
        let at = u32_at(d, 8 + outer * 4);
        let (items, words, n) = (u16_at(d, at), u16_at(d, at + 2), u16_at(d, at + 4));
        let (long, words) = (words & 0x8000 != 0, words & 0x7FFF);
        let (big, small) = if long { (4, 2) } else { (2, 1) };
        if inner >= items || words > n {
            return 0.0;
        }
        let mut p = at + 6 + n * 2 + inner * (words * big + (n - words) * small);
        let mut sum = 0.0;
        for i in 0..n {
            let size = if i < words { big } else { small };
            let Some(b) = d.get(p..p + size) else { return sum };
            let v = match size {
                4 => i32::from_be_bytes([b[0], b[1], b[2], b[3]]) as f32,
                2 => i16::from_be_bytes([b[0], b[1]]) as f32,
                _ => b[0] as i8 as f32,
            };
            p += size;
            sum += v * self.scalars.get(u16_at(d, at + 6 + i * 2)).copied().unwrap_or(0.0);
        }
        sum
    }

    /// The weight of each region a data set uses, for every data set.
    pub fn sets(&self) -> Vec<Vec<f32>> {
        (0..count_at(self.d, 6, 4))
            .map(|o| {
                let at = u32_at(self.d, 8 + o * 4);
                (0..count_at(self.d, at + 4, 2)).map(|i| self.scalars.get(u16_at(self.d, at + 6 + i * 2)).copied().unwrap_or(0.0)).collect()
            })
            .collect()
    }

    /// Delta of a device table, when it is a variation index.
    pub fn device(&self, d: &[u8], off: usize) -> f32 {
        if u16_at(d, off + 4) == 0x8000 { self.delta(u16_at(d, off), u16_at(d, off + 2)) } else { 0.0 }
    }
}

/// All regions of an `ItemVariationStore`.
pub fn store_regions(d: &[u8]) -> Vec<Region> {
    let list = u32_at(d, 2);
    let (axes, regions) = (u16_at(d, list), u16_at(d, list + 2));
    if d.len() < 8 || list + 4 + regions * axes * 6 > d.len() {
        return Vec::new();
    }
    let at = |r: usize, a: usize| list + 4 + (r * axes + a) * 6;
    (0..regions).map(|r| (0..axes).map(|a| (f2dot14(d, at(r, a)), f2dot14(d, at(r, a) + 2), f2dot14(d, at(r, a) + 4))).collect()).collect()
}

/// The peaks of all regions of an `ItemVariationStore`.
pub fn region_peaks(d: &[u8]) -> Vec<Vec<f32>> {
    let list = u32_at(d, 2);
    let (axes, regions) = (u16_at(d, list), u16_at(d, list + 2));
    if d.len() < 8 || list + 4 + regions * axes * 6 > d.len() {
        return Vec::new();
    }
    let mut out: Vec<Vec<f32>> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for r in 0..regions {
        let p: Vec<f32> = (0..axes).map(|a| f2dot14(d, list + 4 + (r * axes + a) * 6 + 2)).collect();
        if p.iter().any(|v| *v != 0.0) && seen.insert(p.iter().map(|v| v.to_bits()).collect::<Vec<_>>()) {
            out.push(p);
        }
    }
    out
}

/// Where a region starts, peaks and ends on every axis.
pub type Region = Vec<(f32, f32, f32)>;

/// The regions a data set of a variation store uses.
pub fn set_regions(d: &[u8], set: usize) -> Vec<Region> {
    if set >= u16_at(d, 6) {
        return Vec::new();
    }
    let (list, at) = (u32_at(d, 2), u32_at(d, 8 + set * 4));
    let (axes, regions) = (u16_at(d, list), u16_at(d, list + 2));
    let n = count_at(d, at + 4, 2);
    if list + 4 + regions * axes * 6 > d.len() || !spend(n * axes) {
        return Vec::new();
    }
    (0..n)
        .map(|i| u16_at(d, at + 6 + i * 2))
        .filter(|r| *r < regions)
        .map(|r| {
            let o = list + 4 + r * axes * 6;
            (0..axes).map(|a| (f2dot14(d, o + a * 6), f2dot14(d, o + a * 6 + 2), f2dot14(d, o + a * 6 + 4))).collect()
        })
        .collect()
}

/// How much an `HVAR` table changes the advance width of a glyph at `loc`.
pub fn hvar_delta(d: &[u8], store: &VarStore, gid: usize) -> f32 {
    let map = u32_at(d, 8);
    let (outer, inner) = if map == 0 { (0, gid) } else { map_index(d, map, gid) };
    store.delta(outer, inner)
}

/// The data set and row that entry `i` of the `DeltaSetIndexMap` at `map` leads to.
pub fn map_index(d: &[u8], map: usize, i: usize) -> (usize, usize) {
    let format = d.get(map + 1).copied().unwrap_or(0) as usize;
    let (count, at) = if d.get(map) == Some(&1) { (u32_at(d, map + 2), map + 6) } else { (u16_at(d, map + 2), map + 4) };
    if count == 0 {
        return (0xFFFF, 0xFFFF);
    }
    let (size, bits) = ((format >> 4 & 3) + 1, (format & 15) + 1);
    let at = at + i.min(count - 1) * size;
    let v = d.get(at..at + size).unwrap_or(&[]).iter().fold(0usize, |a, b| a << 8 | *b as usize);
    (v >> bits, v & ((1 << bits) - 1))
}

/// Add the deltas an `MVAR` table has at `loc` to a master's metrics.
pub fn apply_mvar(d: &[u8], loc: &[f32], m: &mut crate::model::FontMetrics) {
    let (size, count, store) = (u16_at(d, 6), u16_at(d, 8), u16_at(d, 10));
    let Some(store) = d.get(store..).filter(|_| store > 0 && size >= 8).and_then(|s| VarStore::new(s, loc)) else { return };
    for r in 0..count {
        let at = 12 + r * size;
        let Some(tag) = d.get(at..at + 4) else { return };
        let v = store.delta(u16_at(d, at + 4), u16_at(d, at + 6)).round();
        match tag {
            b"cpht" => m.cap_height += v,
            b"xhgt" => m.x_height += v,
            b"hasc" => {
                m.typo_ascender += v;
                m.ascender += v;
            }
            b"hdsc" => {
                m.typo_descender += v;
                m.descender += v;
            }
            b"hlgp" => m.typo_line_gap += v,
            b"hcla" => m.win_ascent = Some(m.win_values().0 + v),
            b"hcld" => m.win_descent = Some(m.win_values().1 + v),
            _ => {}
        }
    }
}

/// One glyph drawn as another where every range (axis, min, max), normalized, holds.
pub type Swap = (String, String, Vec<(usize, f32, f32)>);

/// The glyph swaps of a `GSUB` table's feature variations, and how many records had conditions
/// of a kind that is not known.
pub fn read_swaps(d: &[u8], ends: &[(f32, f32)], layout: &crate::gsub::LayoutModel) -> (Vec<Swap>, usize) {
    let mut out: Vec<Swap> = Vec::new();
    let v = if u16_at(d, 0) == 1 && u16_at(d, 2) >= 1 { u32_at(d, 10) } else { 0 };
    if v == 0 {
        return (out, 0);
    }
    let mut unknown = 0;
    // Per record: the ranges it depends on, and the pairs it adds.
    let mut records: Vec<(Vec<(usize, f32, f32)>, Vec<(String, String)>)> = Vec::new();
    for r in 0..u32_at(d, v + 4).min(512) {
        let (conditions, features) = (u32_at(d, v + 8 + r * 8), u32_at(d, v + 12 + r * 8));
        let mut limits: Vec<(usize, f32, f32)> = Vec::new();
        let mut known = true;
        if conditions > 0 {
            let c = v + conditions;
            for i in 0..count_at(d, c, 4) {
                let at = c + u32_at(d, c + 2 + i * 4);
                let (axis, lo, hi) = (u16_at(d, at + 2), f2dot14(d, at + 4), f2dot14(d, at + 6));
                match ends.get(axis) {
                    Some(e) if u16_at(d, at) == 1 => {
                        if lo > e.0 || hi < e.1 {
                            limits.push((axis, lo.max(e.0), hi.min(e.1)));
                        }
                    }
                    _ => known = false,
                }
            }
        }
        let mut pairs: Vec<(String, String)> = Vec::new();
        if features > 0 {
            let f = v + features;
            for i in 0..count_at(d, f + 4, 6) {
                let (index, alt) = (u16_at(d, f + 6 + i * 6), f + u32_at(d, f + 8 + i * 6));
                let plain = layout.features.get(index).map(|x| x.1.clone()).unwrap_or_default();
                for l in (0..count_at(d, alt + 2, 2)).map(|k| u16_at(d, alt + 4 + k * 2)).filter(|l| !plain.contains(&(*l as u16))) {
                    for s in layout.lookups.get(l).iter().flat_map(|l| &l.subtables) {
                        if let crate::gsub::Subtable::Single(p) = s {
                            if !spend(p.len() * 8) {
                                break;
                            }
                            pairs.extend(p.iter().filter(|x| !pairs.contains(x)).cloned().collect::<Vec<_>>());
                        }
                    }
                }
            }
        }
        if known {
            // A font without limits on any axis swaps everywhere.
            if limits.is_empty() && !ends.is_empty() {
                limits.push((0, ends[0].0, ends[0].1));
            }
            records.push((limits, pairs));
        } else {
            unknown += 1;
        }
    }
    // The first record that fits a place wins, so walk the places between all limits.
    for (axis, end) in ends.iter().enumerate() {
        let here = |r: &Vec<(usize, f32, f32)>| r.first().filter(|l| r.len() == 1 && l.0 == axis).copied();
        let mut cuts: Vec<f32> = records.iter().filter_map(|r| here(&r.0)).flat_map(|l| [l.1, l.2]).chain([end.0, end.1]).collect();
        cuts.sort_by(f32::total_cmp);
        cuts.dedup();
        let mut found: Vec<(&(String, String), f32, f32)> = Vec::new();
        for w in cuts.windows(2) {
            let mid = (w[0] + w[1]) / 2.0;
            let hit = records.iter().find(|r| here(&r.0).is_some_and(|l| l.1 <= mid && mid <= l.2));
            for pair in hit.iter().flat_map(|r| &r.1) {
                match found.iter_mut().find(|s| s.0 == pair && s.2 == w[0]) {
                    Some(s) => s.2 = w[1],
                    None => found.push((pair, w[0], w[1])),
                }
            }
        }
        out.extend(found.into_iter().map(|((from, to), lo, hi)| (from.clone(), to.clone(), vec![(axis, lo, hi)])));
    }
    // Records on several axes, the widest first. Where two swaps overlap a font has a record with
    // both, which says nothing new.
    let mut wide: Vec<_> = records.iter().filter(|r| r.0.len() > 1).collect();
    let size = |r: &[(usize, f32, f32)]| r.iter().map(|l| (l.2 - l.1) / (ends[l.0].1 - ends[l.0].0).max(1e-6)).product::<f32>();
    wide.sort_by(|a, b| size(&b.0).total_cmp(&size(&a.0)));
    for (ranges, pairs) in wide {
        let inside = |other: &[(usize, f32, f32)]| other.iter().all(|o| ranges.iter().any(|r| r.0 == o.0 && r.1 >= o.1 - 1e-3 && r.2 <= o.2 + 1e-3));
        for (from, to) in pairs {
            if !out.iter().any(|s| s.0 == *from && s.1 == *to && inside(&s.2)) {
                out.push((from.clone(), to.clone(), ranges.clone()));
            }
        }
    }
    (out, unknown)
}

struct Tuple {
    peak: Vec<f32>,
    range: Option<(Vec<f32>, Vec<f32>)>,
    /// `None` means every point.
    points: Option<Vec<usize>>,
    dx: Vec<i32>,
    dy: Vec<i32>,
}

/// A parsed `gvar` table.
pub struct Gvar<'a> {
    d: &'a [u8],
    axis_count: usize,
    shared: Vec<Vec<f32>>,
    glyph_count: usize,
    long: bool,
    data_off: usize,
}

fn packed_points(d: &[u8], p: &mut usize) -> Option<Vec<usize>> {
    let mut n = *d.get(*p)? as usize;
    *p += 1;
    if n == 0 {
        return None;
    }
    if n & 0x80 != 0 {
        n = ((n & 0x7F) << 8) | *d.get(*p)? as usize;
        *p += 1;
    }
    let mut out = Vec::with_capacity(n);
    let mut cur = 0usize;
    while out.len() < n {
        let c = *d.get(*p)? as usize;
        *p += 1;
        let run = (c & 0x7F) + 1;
        for _ in 0..run {
            if out.len() >= n {
                break;
            }
            if c & 0x80 != 0 {
                cur += u16_at(d, *p);
                *p += 2;
            } else {
                cur += *d.get(*p)? as usize;
                *p += 1;
            }
            out.push(cur);
        }
    }
    Some(out)
}

/// `None` when the data ends before `n` deltas.
fn packed_deltas(d: &[u8], p: &mut usize, n: usize) -> Option<Vec<i32>> {
    // A byte stands for 64 deltas at most.
    if n > d.len().saturating_sub(*p) * 64 {
        return None;
    }
    let mut out = Vec::with_capacity(n);
    while out.len() < n {
        let c = *d.get(*p)? as usize;
        *p += 1;
        let run = (c & 0x3F) + 1;
        for _ in 0..run {
            if out.len() >= n {
                break;
            }
            if c & 0x80 != 0 {
                out.push(0);
            } else if c & 0x40 != 0 {
                out.push((u16_at(d, *p) as u16 as i16) as i32);
                *p += 2;
            } else {
                out.push(d.get(*p).copied().unwrap_or(0) as i8 as i32);
                *p += 1;
            }
        }
    }
    (*p <= d.len()).then_some(out)
}

impl<'a> Gvar<'a> {
    pub fn parse(d: &'a [u8]) -> Option<Self> {
        if d.len() < 20 || u16_at(d, 0) != 1 {
            return None;
        }
        let axis_count = u16_at(d, 4);
        let (shared_count, shared_off) = (u16_at(d, 6), u32_at(d, 8));
        let shared_count = if fit(d, shared_count * axis_count, shared_off, 2) == shared_count * axis_count { shared_count } else { 0 };
        let shared = (0..shared_count)
            .map(|i| (0..axis_count).map(|a| f2dot14(d, shared_off + (i * axis_count + a) * 2)).collect())
            .collect();
        Some(Gvar { d, axis_count, shared, glyph_count: u16_at(d, 12), long: u16_at(d, 14) & 1 != 0, data_off: u32_at(d, 16) })
    }

    pub fn axis_count(&self) -> usize {
        self.axis_count
    }

    fn glyph_data(&self, gid: usize) -> Option<&'a [u8]> {
        if gid >= self.glyph_count {
            return None;
        }
        let (a, b) = if self.long {
            (u32_at(self.d, 20 + gid * 4), u32_at(self.d, 20 + gid * 4 + 4))
        } else {
            (u16_at(self.d, 20 + gid * 2) * 2, u16_at(self.d, 20 + gid * 2 + 2) * 2)
        };
        if b <= a || self.data_off + b > self.d.len() {
            return None;
        }
        Some(&self.d[self.data_off + a..self.data_off + b])
    }

    fn tuples(&self, gid: usize, point_count: usize) -> Vec<Tuple> {
        self.glyph_data(gid).map_or(Vec::new(), |g| self.read_tuples(g, u16_at(g, 2), point_count, false))
    }

    /// `flat` data, as in `cvar`, has one number per point instead of two.
    fn read_tuples(&self, g: &[u8], mut data: usize, point_count: usize, flat: bool) -> Vec<Tuple> {
        let count_field = u16_at(g, 0);
        let count = count_field & 0x0FFF;
        let mut head = 4;
        let shared_points = if count_field & 0x8000 != 0 {
            let mut p = data;
            let pts = packed_points(g, &mut p);
            data = p;
            Some(pts)
        } else {
            None
        };
        let mut out = Vec::new();
        for _ in 0..count {
            let (size, index) = (u16_at(g, head), u16_at(g, head + 2));
            head += 4;
            let own = [0x8000, 0x4000, 0x4000].iter().filter(|b| index & **b != 0).count();
            // The data of a tuple is its own, so all of them together are no longer than the glyph's.
            let Some(body) = g.get(..data + size).filter(|_| head + own * self.axis_count * 2 <= g.len()) else {
                note_damage();
                break;
            };
            let read_tuple = |head: &mut usize| -> Vec<f32> {
                let t = (0..self.axis_count).map(|a| f2dot14(g, *head + a * 2)).collect();
                *head += self.axis_count * 2;
                t
            };
            let peak = if index & 0x8000 != 0 {
                read_tuple(&mut head)
            } else {
                self.shared.get(index & 0x0FFF).cloned().unwrap_or_else(|| vec![0.0; self.axis_count])
            };
            let range = if index & 0x4000 != 0 {
                let s = read_tuple(&mut head);
                let e = read_tuple(&mut head);
                Some((s, e))
            } else {
                None
            };
            let mut p = data;
            let points = if index & 0x2000 != 0 { packed_points(body, &mut p) } else { shared_points.clone().flatten() };
            let n = points.as_ref().map(|v| v.len()).unwrap_or(point_count);
            data += size;
            let deltas = packed_deltas(body, &mut p, n).and_then(|dx| Some((dx, if flat { Vec::new() } else { packed_deltas(body, &mut p, n)? })));
            let Some((dx, dy)) = deltas else {
                note_damage();
                continue;
            };
            out.push(Tuple { peak, range, points, dx, dy });
        }
        out
    }

    /// `cvar`: how far each of `n` control values is off at `loc`.
    pub fn control_values(d: &'a [u8], axis_count: usize, n: usize, loc: &[f32]) -> Vec<f32> {
        // Laid out like the data of one glyph, after 4 bytes of version.
        let cvar = Gvar { d, axis_count, shared: Vec::new(), glyph_count: 0, long: true, data_off: 0 };
        let mut out = vec![0.0; n];
        let Some(body) = d.get(4..).filter(|b| b.len() >= 4) else { return out };
        for t in cvar.read_tuples(body, u16_at(body, 2).saturating_sub(4), n, true) {
            let k = cvar.scalar(&t, loc);
            for (i, v) in t.dx.iter().enumerate() {
                let at = t.points.as_ref().map_or(Some(i), |p| p.get(i).copied());
                if let Some(o) = at.and_then(|i| out.get_mut(i)) {
                    *o += *v as f32 * k;
                }
            }
        }
        out
    }

    /// The regions in which a glyph changes.
    pub fn regions(&self, gid: usize) -> Vec<Region> {
        let full = |t: Tuple| {
            let (s, e) = t.range.unwrap_or_else(|| (t.peak.iter().map(|p| p.min(0.0)).collect(), t.peak.iter().map(|p| p.max(0.0)).collect()));
            t.peak.iter().zip(s).zip(e).map(|((p, s), e)| (s, *p, e)).collect()
        };
        self.tuples(gid, 0).into_iter().map(full).collect()
    }

    /// Every distinct variation peak used by any glyph, in normalized coordinates.
    pub fn peaks(&self) -> Vec<Vec<f32>> {
        let mut seen = std::collections::BTreeSet::new();
        let mut out = Vec::new();
        for gid in 0..self.glyph_count {
            let Some(g) = self.glyph_data(gid) else { continue };
            let count = u16_at(g, 0) & 0x0FFF;
            let mut head = 4;
            for _ in 0..count {
                let index = u16_at(g, head + 2);
                head += 4;
                if index & 0x8000 != 0 && head + self.axis_count * 2 > g.len() {
                    break;
                }
                let peak: Vec<f32> = if index & 0x8000 != 0 {
                    let t = (0..self.axis_count).map(|a| f2dot14(g, head + a * 2)).collect();
                    head += self.axis_count * 2;
                    t
                } else {
                    self.shared.get(index & 0x0FFF).cloned().unwrap_or_default()
                };
                if index & 0x4000 != 0 {
                    head += self.axis_count * 4;
                }
                let key: Vec<i32> = peak.iter().map(|v| (v * 16384.0).round() as i32).collect();
                if key.iter().any(|v| *v != 0) && seen.insert(key) {
                    out.push(peak);
                }
            }
        }
        out
    }

    /// How much of a tuple counts at `loc`.
    fn scalar(&self, t: &Tuple, loc: &[f32]) -> f32 {
        let mut scalar = 1.0f32;
        for a in 0..self.axis_count {
            let peak = t.peak.get(a).copied().unwrap_or(0.0);
            if peak == 0.0 {
                continue;
            }
            let v = loc.get(a).copied().unwrap_or(0.0);
            let (start, end) = match &t.range {
                Some((s, e)) => (s[a], e[a]),
                None => (peak.min(0.0), peak.max(0.0)),
            };
            if start > peak || peak > end || (start < 0.0 && end > 0.0) {
                continue;
            }
            if (v - peak).abs() < 1e-6 {
                continue;
            }
            if v <= start || v >= end {
                return 0.0;
            }
            scalar *= if v < peak { (v - start) / (peak - start) } else { (end - v) / (end - peak) };
        }
        scalar
    }

    /// Deltas of a glyph at the normalized location `loc`. `pts` are the glyph's own points
    /// (for a composite: one per component), `ends` the last point index of each contour
    /// (empty for a composite). Four phantom points follow: the result has `pts.len() + 4` entries.
    pub fn deltas(&self, gid: usize, pts: &[(f32, f32)], ends: &[usize], loc: &[f32]) -> Vec<(f32, f32)> {
        let total = pts.len() + 4;
        let mut out = vec![(0.0f32, 0.0f32); total];
        for t in self.tuples(gid, total) {
            let scalar = self.scalar(&t, loc);
            if scalar == 0.0 {
                continue;
            }
            match &t.points {
                None => {
                    for i in 0..total {
                        out[i].0 += t.dx[i] as f32 * scalar;
                        out[i].1 += t.dy[i] as f32 * scalar;
                    }
                }
                Some(points) => {
                    let mut d: Vec<Option<(f32, f32)>> = vec![None; total];
                    for (k, &pi) in points.iter().enumerate() {
                        if pi < total {
                            d[pi] = Some((t.dx[k] as f32, t.dy[k] as f32));
                        }
                    }
                    interpolate_untouched(&mut d, pts, ends);
                    for i in 0..total {
                        if let Some((x, y)) = d[i] {
                            out[i].0 += x * scalar;
                            out[i].1 += y * scalar;
                        }
                    }
                }
            }
        }
        out
    }
}

/// Interpolation of untouched points (IUP): inside each contour, a point without a delta
/// gets one from its nearest touched neighbours on both sides.
fn interpolate_untouched(d: &mut [Option<(f32, f32)>], pts: &[(f32, f32)], ends: &[usize]) {
    let mut start = 0usize;
    for &end in ends {
        if end < start || end >= pts.len() {
            break;
        }
        let n = end - start + 1;
        let touched: Vec<usize> = (start..=end).filter(|&i| d[i].is_some()).collect();
        if !touched.is_empty() && touched.len() < n {
            for k in 0..touched.len() {
                let (a, b) = (touched[k], touched[(k + 1) % touched.len()]);
                let mut i = if a == end { start } else { a + 1 };
                while i != b {
                    let (da, db) = (d[a].unwrap(), d[b].unwrap());
                    let one = |ca: f32, cb: f32, c: f32, da: f32, db: f32| -> f32 {
                        let (lo, hi, dlo, dhi) = if ca <= cb { (ca, cb, da, db) } else { (cb, ca, db, da) };
                        if c <= lo {
                            dlo
                        } else if c >= hi {
                            dhi
                        } else {
                            dlo + (c - lo) / (hi - lo) * (dhi - dlo)
                        }
                    };
                    let x = if (pts[a].0 - pts[b].0).abs() < 1e-6 {
                        if (da.0 - db.0).abs() < 1e-6 { da.0 } else { 0.0 }
                    } else {
                        one(pts[a].0, pts[b].0, pts[i].0, da.0, db.0)
                    };
                    let y = if (pts[a].1 - pts[b].1).abs() < 1e-6 {
                        if (da.1 - db.1).abs() < 1e-6 { da.1 } else { 0.0 }
                    } else {
                        one(pts[a].1, pts[b].1, pts[i].1, da.1, db.1)
                    };
                    d[i] = Some((x, y));
                    i = if i == end { start } else { i + 1 };
                }
                if touched.len() == 1 {
                    break;
                }
            }
        }
        start = end + 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swaps_and_metrics_that_vary_come_back() {
        let mut p = crate::opentype::seed_demo_project();
        let (name, top) = p.masters.iter().map(|m| (m.name.clone(), m.location["wght"])).max_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
        p.masters.iter_mut().find(|m| m.name == name).unwrap().metrics.x_height += 37.0;
        let mut alt = p.glyphs["A"].clone();
        alt.name = "A.alt".into();
        alt.unicode = None;
        for l in alt.layers.values_mut() {
            l.advance_width += 11.0;
        }
        p.glyphs.insert("A.alt".into(), alt);
        crate::actions::add_bracket(&mut p, "A", "wght", 600.0, top, "A.alt").unwrap();
        let mut counts = Vec::new();
        for _ in 0..2 {
            p = crate::importers::import_ttf_bytes(&crate::ttf_compiler::try_compile_variable_ttf(&p).unwrap()).unwrap();
            let heavy = p.masters.iter().max_by(|a, b| a.location["wght"].total_cmp(&b.location["wght"])).unwrap();
            assert_eq!(heavy.metrics.x_height - p.masters[0].metrics.x_height, 37.0);
            for l in p.glyphs["A"].layers.values() {
                assert_eq!(l.bracket_layers.len(), 1);
                let b = &l.bracket_layers[0];
                assert_eq!((b.name.as_str(), b.min_value.round(), b.max_value), ("A.alt", 600.0, top));
            }
            counts.push(p.glyphs.len());
        }
        assert_eq!(counts[0], counts[1], "no copies of the swapped glyph pile up");
    }

    /// Axes AAAA and BBBB, 0 to 100: AAAA at its end moves BBBB by a half.
    fn two_axes_avar2() -> Vec<u8> {
        let mut d = Vec::new();
        let mut w = |v: &[u16]| v.iter().for_each(|x| d.extend(x.to_be_bytes()));
        w(&[2, 0, 0, 2, 0, 0]); // no maps
        w(&[0, 20, 0, 26]); // index map, store
        w(&[0x0000, 2, 0x0100]); // entries of one byte: nothing has row 1, BBBB has row 0
        w(&[1, 0, 12, 1, 0, 28]);
        w(&[2, 1, 0, 0x4000, 0x4000, 0, 0, 0]);
        w(&[1, 1, 1, 0, 0x2000]);
        d
    }

    #[test]
    fn avar_version_2_moves_axes_by_others() {
        let axis = |t: &str| crate::model::DesignAxis { tag: t.into(), name: t.into(), min: 0.0, default: 0.0, max: 100.0 };
        let mut p = crate::model::new_blank_font("Two", &["A".to_string()]);
        p.axes = vec![axis("AAAA"), axis("BBBB")];
        let v = Avar2::read(&two_axes_avar2(), &p.axes).expect("version 2");
        assert_eq!(v.apply(&[1.0, 0.0]), [1.0, 0.5]);
        assert_eq!(v.apply(&[0.5, 0.9]), [0.5, 1.0]);
        p.avar2 = Some(v);

        // Only BBBB has a master, yet AAAA stays and acts through it.
        p.masters.push(crate::model::MasterDef { name: "Wide".into(), location: [("BBBB".to_string(), 100.0)].into(), ..p.masters[0].clone() });
        let mut wide = p.glyphs["A"].layers["Regular"].clone();
        (wide.master_name, wide.advance_width) = ("Wide".into(), 700.0);
        p.glyphs.get_mut("A").unwrap().layers.insert("Wide".into(), wide);
        let p = crate::project_io::project_from_str(&crate::project_io::project_to_string(&p)).unwrap();
        let at = [("AAAA".to_string(), 100.0)].into();
        let one = crate::instances::instantiate(&p, &at, "One").unwrap();
        assert_eq!(one.glyphs["A"].layers["One"].advance_width, 600.0);
        assert_eq!(crate::ttf_compiler::variation_axes(&p).len(), 2);
        let bytes = crate::ttf_compiler::try_compile_variable_ttf(&p).unwrap();
        assert!(bytes.windows(two_axes_avar2().len()).any(|w| w == two_axes_avar2()));

        // Other axes: the table no longer applies, which is said.
        let mut q = p.clone();
        let said = crate::codemode::execute_script(&mut q, "action(\"axis\", \"BBBB 0 0 200\"); check()");
        assert_eq!(said.logs.iter().filter(|l| l.contains("`avar` version 2")).count(), 2, "{:?}", said.logs);
        assert_eq!(crate::ttf_compiler::variation_axes(&q).len(), 1);
        assert!(crate::ttf_compiler::avar2_warning(&p).is_none());

        // Exported as a font of its own, a master is itself and keeps its name.
        let dir = std::env::temp_dir().join(format!("gf-avar2-{}", std::process::id()));
        let mut q = p.clone();
        q.masters[1].location = [("AAAA".to_string(), 100.0)].into();
        let made = crate::instances::export_all(&q, &dir).unwrap();
        let back = crate::formats_io::open_any(std::path::Path::new(&made[1].0)).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(back.glyphs["A"].layers.values().next().unwrap().advance_width, 700.0);
    }

    #[test]
    fn avar_version_2_leads_to_a_side_an_axis_does_not_have() {
        let axis = |t: &str| crate::model::DesignAxis { tag: t.into(), name: t.into(), min: 0.0, default: 0.0, max: 100.0 };
        let mut p = crate::model::new_blank_font("Two", &["A".to_string()]);
        p.axes = vec![axis("AAAA"), axis("BBBB")];
        // AAAA moves BBBB by -1/2, below its default, where its only master stands.
        let mut table = two_axes_avar2();
        let end = table.len();
        table[end - 2..].copy_from_slice(&0xE000u16.to_be_bytes());
        p.avar2 = Avar2::read(&table, &p.axes);
        p.masters.push(crate::model::MasterDef { name: "Below".into(), location: [("BBBB".to_string(), -50.0)].into(), ..p.masters[0].clone() });
        let below = crate::model::GlyphLayer { master_name: "Below".into(), advance_width: 700.0, ..p.glyphs["A"].layers["Regular"].clone() };
        p.glyphs.get_mut("A").unwrap().layers.insert("Below".into(), below);
        let p = crate::importers::import_ttf_bytes(&crate::ttf_compiler::try_compile_variable_ttf(&p).unwrap()).unwrap();
        assert_eq!(p.masters.len(), 2);
        assert_eq!(p.masters[1].location["BBBB"], -50.0);
        let wide = |v: f32| crate::instances::instantiate(&p, &[("AAAA".to_string(), v)].into(), "x").unwrap();
        assert_eq!([0.0, 100.0].map(|v| wide(v).glyphs["A"].layers["x"].advance_width), [500.0, 700.0]);
        // The new font says where on the axes it was taken.
        assert_eq!(wide(100.0).masters[0].location["AAAA"], 100.0);
        assert_eq!(wide(100.0).masters[0].location["BBBB"], 0.0);
    }

    #[test]
    fn axis_maps_run_both_ways() {
        let map = [(-1.0, -1.0), (0.0, 0.0), (0.5, 0.25), (1.0, 1.0)];
        assert!((apply_map(&map, 0.5, false) - 0.25).abs() < 1e-6);
        assert!((apply_map(&map, 0.25, true) - 0.5).abs() < 1e-6);
        assert!((apply_map(&map, 0.75, false) - 0.625).abs() < 1e-6);
        assert_eq!(apply_map(&[], 0.3, false), 0.3);
    }

    #[test]
    fn untouched_points_are_interpolated_between_touched_neighbours() {
        // A square whose two right-hand corners move right by 100: the untouched left ones stay,
        // and a point in the middle of the bottom edge moves by half.
        let pts = [(0.0, 0.0), (50.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)];
        let mut d = vec![Some((0.0, 0.0)), None, Some((100.0, 0.0)), Some((100.0, 0.0)), None];
        interpolate_untouched(&mut d, &pts, &[4]);
        assert_eq!(d[1], Some((50.0, 0.0)));
        assert_eq!(d[4], Some((0.0, 0.0)));
    }
}
