//! Image tracing: a PNG, JPEG, TIFF, PGM or PPM picture becomes contours with lines and cubic curves.

use crate::model::{Contour, Node, NodeKind, Pt};
use std::collections::HashMap;

/// Ink per pixel, 0 (paper) to 255 (ink).
pub struct Bitmap {
    pub width: usize,
    pub height: usize,
    pub ink: Vec<u8>,
}

// =============================================================================
// Reading images
// =============================================================================

pub(crate) fn inflate(d: &[u8], limit: usize) -> Option<Vec<u8>> {
    struct Bits<'a>(&'a [u8], usize);
    impl Bits<'_> {
        fn get(&mut self, n: usize) -> Option<usize> {
            let mut v = 0;
            for i in 0..n {
                v |= ((*self.0.get(self.1 / 8)? as usize >> (self.1 % 8)) & 1) << i;
                self.1 += 1;
            }
            Some(v)
        }
        /// Canonical Huffman decoding: `counts` per length and the symbols in code order.
        fn symbol(&mut self, t: &(Vec<usize>, Vec<usize>)) -> Option<usize> {
            let (mut code, mut first, mut index) = (0usize, 0usize, 0usize);
            for len in 1..=15 {
                code |= self.get(1)?;
                let n = t.0[len];
                if code < first + n {
                    return t.1.get(index + code - first).copied();
                }
                index += n;
                first = (first + n) << 1;
                code <<= 1;
            }
            None
        }
    }
    let table = |lens: &[usize]| {
        let mut counts = vec![0; 16];
        lens.iter().for_each(|&l| counts[l] += 1);
        counts[0] = 0;
        let mut syms: Vec<usize> = (0..lens.len()).filter(|&i| lens[i] > 0).collect();
        syms.sort_by_key(|&i| (lens[i], i));
        (counts, syms)
    };
    const LEN: [usize; 29] = [3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258];
    const DIST: [usize; 30] = [1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577];
    let mut b = Bits(d, 0);
    let mut out: Vec<u8> = Vec::new();
    loop {
        let last = b.get(1)? == 1;
        let (lit, dist) = match b.get(2)? {
            0 => {
                let at = b.1.div_ceil(8);
                let n = u16::from_le_bytes([*d.get(at)?, *d.get(at + 1)?]) as usize;
                out.extend_from_slice(d.get(at + 4..at + 4 + n)?);
                b.1 = (at + 4 + n) * 8;
                if last || out.len() > limit {
                    break;
                }
                continue;
            }
            1 => {
                let l: Vec<usize> = (0..288).map(|i| if i < 144 { 8 } else if i < 256 { 9 } else if i < 280 { 7 } else { 8 }).collect();
                (table(&l), table(&[5; 30]))
            }
            2 => {
                let (nl, nd, nc) = (b.get(5)? + 257, b.get(5)? + 1, b.get(4)? + 4);
                let mut cl = [0; 19];
                for &i in [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15].iter().take(nc) {
                    cl[i] = b.get(3)?;
                }
                let ct = table(&cl);
                let mut lens = Vec::new();
                while lens.len() < nl + nd {
                    match b.symbol(&ct)? {
                        16 => {
                            let v = *lens.last()?;
                            let n = 3 + b.get(2)?;
                            lens.extend(std::iter::repeat(v).take(n));
                        }
                        17 => {
                            let n = 3 + b.get(3)?;
                            lens.extend(std::iter::repeat(0).take(n));
                        }
                        18 => {
                            let n = 11 + b.get(7)?;
                            lens.extend(std::iter::repeat(0).take(n));
                        }
                        v => lens.push(v),
                    }
                }
                (table(&lens[..nl]), table(&lens[nl..nl + nd]))
            }
            _ => return None,
        };
        loop {
            match b.symbol(&lit)? {
                256 => break,
                s if s < 256 => out.push(s as u8),
                s => {
                    let i = s - 257;
                    let extra = if (8..28).contains(&i) { (i - 4) / 4 } else { 0 };
                    let n = LEN.get(i)? + b.get(extra)?;
                    let di = b.symbol(&dist)?;
                    let back = DIST.get(di)? + b.get(if di < 4 { 0 } else { (di - 2) / 2 })?;
                    let from = out.len().checked_sub(back)?;
                    for k in 0..n {
                        out.push(out[from + k]);
                    }
                }
            }
            if out.len() > limit {
                return None;
            }
        }
        if last {
            break;
        }
    }
    Some(out)
}

fn read_png(d: &[u8]) -> Option<Bitmap> {
    let mut ink = Vec::new();
    let (width, height) = png_pixels(d, 40_000_000, |c| ink.push(darkness(c)))?;
    Some(Bitmap { width, height, ink })
}

fn darkness([r, g, b, a]: [u32; 4]) -> u8 {
    let light = (r * 299 + g * 587 + b * 114) / 1000;
    ((255 - light) * a / 255) as u8
}

/// A PNG, JPEG or TIFF picture as straight RGBA, with its width and height; `None` past `limit` pixels.
pub(crate) fn rgba(d: &[u8], limit: usize) -> Option<(usize, usize, Vec<u8>)> {
    match d {
        [0xFF, 0xD8, ..] => crate::jpeg::rgba(d, limit),
        [b'I', b'I', ..] | [b'M', b'M', ..] => crate::tiff::rgba(d, limit),
        _ => png_rgba(d, limit),
    }
}

/// Width and height of a picture that [`rgba`] knows.
pub(crate) fn size(d: &[u8]) -> Option<(usize, usize)> {
    crate::jpeg::size(d).or_else(|| crate::tiff::size(d)).or_else(|| png_size(d))
}

fn png_rgba(d: &[u8], limit: usize) -> Option<(usize, usize, Vec<u8>)> {
    let mut out = Vec::new();
    let (w, h) = png_pixels(d, limit, |c| out.extend(c.map(|v| v.min(255) as u8)))?;
    Some((w, h, out))
}

fn png_size(d: &[u8]) -> Option<(usize, usize)> {
    let be = |i: usize| d.get(i..i + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize);
    let (w, h) = (be(16)?, be(20)?);
    (d.starts_with(b"\x89PNG\r\n\x1a\n") && *d.get(28)? == 0 && w > 0 && h > 0).then_some((w, h))
}

/// Gives the colour of every pixel to `put`, row by row, and returns the size.
fn png_pixels(d: &[u8], limit: usize, mut put: impl FnMut([u32; 4])) -> Option<(usize, usize)> {
    if !d.starts_with(b"\x89PNG\r\n\x1a\n") {
        return None;
    }
    let be = |i: usize| d.get(i..i + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize);
    let (mut w, mut h, mut depth, mut kind) = (0usize, 0usize, 8usize, 0u8);
    let (mut idat, mut palette, mut alpha) = (Vec::new(), Vec::new(), Vec::new());
    let mut at = 8;
    while let Some(n) = be(at) {
        let body = d.get(at + 8..at.checked_add(8)?.checked_add(n)?)?;
        match &d[at + 4..at + 8] {
            b"IHDR" => {
                (w, h) = (be(at + 8)?, be(at + 12)?);
                (depth, kind) = (*body.get(8)? as usize, *body.get(9)?);
                if *body.get(12)? != 0 {
                    return None; // interlaced
                }
            }
            b"PLTE" => palette = body.to_vec(),
            b"tRNS" => alpha = body.to_vec(),
            b"IDAT" => idat.extend_from_slice(body),
            b"IEND" => break,
            _ => {}
        }
        at += 12 + n;
    }
    let channels = match kind {
        0 | 3 => 1,
        2 => 3,
        4 => 2,
        6 => 4,
        _ => return None,
    };
    if w == 0 || h == 0 || w.checked_mul(h)? > limit || !matches!(depth, 1 | 2 | 4 | 8 | 16) {
        return None;
    }
    let row = (w * channels * depth).div_ceil(8);
    let bpp = (channels * depth).div_ceil(8);
    let raw = inflate(idat.get(2..)?, (row + 1) * h)?;
    let mut prev = vec![0u8; row];
    if raw.len() < (row + 1) * h {
        return None;
    }
    for line in raw.chunks_exact(row + 1).take(h) {
        let mut cur = line[1..].to_vec();
        for i in 0..row {
            let a = if i >= bpp { cur[i - bpp] as i32 } else { 0 };
            let (b, c) = (prev[i] as i32, if i >= bpp { prev[i - bpp] as i32 } else { 0 });
            let add = match line[0] {
                0 => 0,
                1 => a,
                2 => b,
                3 => (a + b) / 2,
                _ => {
                    let p = a + b - c;
                    let (pa, pb, pc) = ((p - a).abs(), (p - b).abs(), (p - c).abs());
                    if pa <= pb && pa <= pc { a } else if pb <= pc { b } else { c }
                }
            };
            cur[i] = cur[i].wrapping_add(add as u8);
        }
        let sample = |x: usize, c: usize| -> u32 {
            let k = x * channels + c;
            match depth {
                8 => cur[k] as u32,
                16 => cur[k * 2] as u32,
                _ => {
                    let v = (cur[k * depth / 8] as u32 >> (8 - depth - k * depth % 8)) & ((1 << depth) - 1);
                    if kind == 3 { v } else { v * 255 / ((1 << depth) - 1) }
                }
            }
        };
        for x in 0..w {
            let (r, g, b, a) = match kind {
                0 => (sample(x, 0), sample(x, 0), sample(x, 0), 255),
                2 => (sample(x, 0), sample(x, 1), sample(x, 2), 255),
                3 => {
                    let i = sample(x, 0) as usize;
                    let p = |k: usize| palette.get(i * 3 + k).copied().unwrap_or(0) as u32;
                    (p(0), p(1), p(2), alpha.get(i).copied().unwrap_or(255) as u32)
                }
                4 => (sample(x, 0), sample(x, 0), sample(x, 0), sample(x, 1)),
                _ => (sample(x, 0), sample(x, 1), sample(x, 2), sample(x, 3)),
            };
            put([r, g, b, a]);
        }
        prev = cur;
    }
    Some((w, h))
}

/// Binary or text PGM and PPM.
fn read_pnm(d: &[u8]) -> Option<Bitmap> {
    let kind = *d.get(1)?;
    let mut at = 2;
    let mut number = || -> Option<usize> {
        loop {
            match *d.get(at)? {
                b'#' => at += d[at..].iter().position(|&c| c == b'\n')?,
                c if c.is_ascii_whitespace() => at += 1,
                _ => break,
            }
        }
        let n = d[at..].iter().take_while(|c| c.is_ascii_digit()).count();
        let v = std::str::from_utf8(&d[at..at + n]).ok()?.parse().ok()?;
        at += n;
        Some(v)
    };
    let (w, h, max) = (number()?, number()?, number()?);
    let ch = if matches!(kind, b'3' | b'6') { 3 } else { 1 };
    if w == 0 || h == 0 || w.checked_mul(h)? > 40_000_000 || max == 0 || max > 255 {
        return None;
    }
    let v: Vec<usize> = match kind {
        b'2' | b'3' => (0..w * h * ch).map(|_| number()).collect::<Option<_>>()?,
        b'5' | b'6' => d.get(at + 1..at + 1 + w * h * ch)?.iter().map(|&b| b as usize).collect(),
        _ => return None,
    };
    let ink = v.chunks(ch).map(|p| (255 - (p.iter().sum::<usize>() * 255 / (max * ch)).min(255)) as u8).collect();
    Some(Bitmap { width: w, height: h, ink })
}

pub fn read_image(d: &[u8]) -> Result<Bitmap, String> {
    let r = if d.starts_with(b"\x89PNG") {
        read_png(d)
    } else if d.starts_with(b"P") {
        read_pnm(d)
    } else if d.starts_with(&[0xFF, 0xD8]) || d.starts_with(b"II") || d.starts_with(b"MM") {
        rgba(d, 40_000_000).map(|(width, height, px)| Bitmap { width, height, ink: px.chunks_exact(4).map(|c| darkness([0, 1, 2, 3].map(|i| c[i] as u32))).collect() })
    } else {
        return Err("only PNG, JPEG, TIFF, PGM and PPM images can be traced".into());
    };
    r.ok_or_else(|| "this image is damaged or uses an unsupported form (such as interlaced PNG)".into())
}

// =============================================================================
// Tracing
// =============================================================================

/// Outlines at half ink, in pixels, y down. The ink is always on the same side of the path.
fn loops(b: &Bitmap, level: f32) -> Vec<Vec<Pt>> {
    let v = |x: i64, y: i64| if x < 0 || y < 0 || x >= b.width as i64 || y >= b.height as i64 { 0.0 } else { b.ink[y as usize * b.width + x as usize] as f32 };
    // An edge joins two neighbouring pixel centres: (x, y, vertical?).
    type Edge = (i64, i64, bool);
    let mut next: HashMap<Edge, Edge> = HashMap::new();
    let mut order: Vec<Edge> = Vec::new();
    for y in -1..b.height as i64 {
        for x in -1..b.width as i64 {
            let c = [v(x, y) >= level, v(x + 1, y) >= level, v(x + 1, y + 1) >= level, v(x, y + 1) >= level];
            if c.iter().all(|k| *k == c[0]) {
                continue;
            }
            let e: [Edge; 4] = [(x, y, false), (x + 1, y, true), (x, y + 1, false), (x, y, true)];
            for i in 0..4 {
                if c[i] && !c[(i + 1) % 4] {
                    if let Some(j) = (1..4).map(|k| (i + k) % 4).find(|&j| !c[j] && c[(j + 1) % 4]) {
                        next.insert(e[i], e[j]);
                        order.push(e[i]);
                    }
                }
            }
        }
    }
    let point = |e: Edge| {
        let (x, y, down) = e;
        let (p, q) = (v(x, y), if down { v(x, y + 1) } else { v(x + 1, y) });
        let t = ((level - p) / (q - p)).clamp(0.0, 1.0);
        // Pixel centres sit at half units.
        if down { Pt::new(x as f32 + 0.5, y as f32 + 0.5 + t) } else { Pt::new(x as f32 + 0.5 + t, y as f32 + 0.5) }
    };
    let mut out = Vec::new();
    for start in order {
        let mut path = Vec::new();
        let mut e = start;
        while let Some(n) = next.remove(&e) {
            path.push(point(e));
            e = n;
        }
        if path.len() > 7 {
            out.push(path);
        }
    }
    out
}

/// Indices where the outline turns sharply.
fn corners(p: &[Pt]) -> Vec<usize> {
    let n = p.len();
    let reach = 5.min(n / 4).max(1);
    let turn: Vec<f32> = (0..n)
        .map(|i| {
            let a = p[i].sub(p[(i + n - reach) % n]).norm();
            let b = p[(i + reach) % n].sub(p[i]).norm();
            (a.x * b.x + a.y * b.y).clamp(-1.0, 1.0).acos().to_degrees()
        })
        .collect();
    (0..n)
        .filter(|&i| turn[i] > 48.0 && (1..=reach).all(|k| turn[i] >= turn[(i + k) % n] && turn[i] > turn[(i + n - k) % n]))
        .collect()
}

/// Where a smooth outline needs a point: at both ends of its straight parts, and at the extremes
/// of the curves between them.
fn bends(p: &[Pt]) -> Vec<usize> {
    let n = p.len();
    if n < 40 {
        return Vec::new();
    }
    const REACH: usize = 6;
    let turn = |i: usize| {
        let (a, b) = (p[i].sub(p[(i + n - REACH) % n]).norm(), p[(i + REACH) % n].sub(p[i]).norm());
        (a.x * b.y - a.y * b.x).abs()
    };
    let level: Vec<bool> = (0..n).map(|i| turn(i) < 0.022).collect();
    let mut marks = Vec::new();
    let mut straight = level.clone();
    // Runs of level points that are long enough to be a straight part.
    if let Some(from) = (0..n).find(|&i| !level[i]) {
        let mut k = 0;
        while k < n {
            let len = (k..n).take_while(|&j| level[(from + j) % n]).count();
            if len > 2 * REACH {
                marks.extend([(from + k) % n, (from + k + len - 1) % n]);
            } else {
                (k..k + len).for_each(|j| straight[(from + j) % n] = false);
            }
            k += len.max(1);
        }
    }
    let steep = |i: usize, f: &dyn Fn(Pt) -> f32| {
        let (a, b, c) = (f(p[(i + n - 3) % n]), f(p[i]), f(p[(i + 3) % n]));
        (b - a) * (c - b) <= 0.0
    };
    for f in [&(|q: Pt| q.x) as &dyn Fn(Pt) -> f32, &|q: Pt| q.y] {
        let at: Vec<usize> = (0..n).filter(|&i| !straight[i] && steep(i, f)).collect();
        for run in at.chunk_by(|a, b| b - a <= 2) {
            let m = run[run.len() / 2];
            // An end of a straight part next to it will do.
            if marks.iter().all(|&k| { let d = k.abs_diff(m); d.min(n - d) > REACH }) {
                marks.push(m);
            }
        }
    }
    marks.sort_unstable();
    marks.dedup();
    if marks.len() < 2 { Vec::new() } else { marks }
}

fn dot(a: Pt, b: Pt) -> f32 {
    a.x * b.x + a.y * b.y
}

/// Least-squares cubic through `p` with fixed end tangents (Schneider), split where it misses.
pub(crate) fn fit(p: &[Pt], t0: Pt, t1: Pt, tol: f32, depth: usize, out: &mut Vec<Node>) {
    let n = p.len();
    let (a, b) = (p[0], p[n - 1]);
    let chord = b.sub(a);
    let len = chord.len().max(1e-6);
    let off = |q: Pt| (chord.x * (q.y - a.y) - chord.y * (q.x - a.x)).abs() / len;
    if n < 3 || (a.dist(b) > 1e-3 && p.iter().all(|&q| off(q) <= tol * 0.6)) {
        out.push(Node::on(b.x, b.y, NodeKind::Corner));
        return;
    }
    let mut u = vec![0.0f32; n];
    for i in 1..n {
        u[i] = u[i - 1] + p[i].dist(p[i - 1]);
    }
    let total = u[n - 1].max(1e-6);
    u.iter_mut().for_each(|v| *v /= total);
    let (mut c1, mut c2) = (a, b);
    let mut worst = (f32::MAX, n / 2);
    for _ in 0..5 {
        let (mut c00, mut c01, mut c11, mut x0, mut x1) = (0.0f32, 0.0, 0.0, 0.0, 0.0);
        for (q, &t) in p.iter().zip(&u) {
            let s = 1.0 - t;
            let (b0, b1, b2, b3) = (s * s * s, 3.0 * s * s * t, 3.0 * s * t * t, t * t * t);
            let (v0, v1) = (t0.scale(b1), t1.scale(b2));
            let r = q.sub(a.scale(b0 + b1).add(b.scale(b2 + b3)));
            c00 += dot(v0, v0);
            c01 += dot(v0, v1);
            c11 += dot(v1, v1);
            x0 += dot(v0, r);
            x1 += dot(v1, r);
        }
        let det = c00 * c11 - c01 * c01;
        let third = len / 3.0;
        let (mut l0, mut l1) = if det.abs() > 1e-9 { ((x0 * c11 - x1 * c01) / det, (c00 * x1 - c01 * x0) / det) } else { (third, third) };
        let max = total;
        if !(l0 > 0.02 * total && l0 < max) || !(l1 > 0.02 * total && l1 < max) {
            (l0, l1) = (third, third);
        }
        (c1, c2) = (a.add(t0.scale(l0)), b.add(t1.scale(l1)));
        worst = (0.0, n / 2);
        for i in 1..n - 1 {
            let t = u[i];
            let s = 1.0 - t;
            let at = crate::geometry::eval_cubic(a, c1, c2, b, t);
            let d1 = c1.sub(a).scale(3.0 * s * s).add(c2.sub(c1).scale(6.0 * s * t)).add(b.sub(c2).scale(3.0 * t * t));
            let e = at.sub(p[i]);
            if e.len() > worst.0 {
                worst = (e.len(), i);
            }
            // One Newton step towards the nearest parameter.
            let g = dot(d1, d1);
            if g > 1e-9 {
                u[i] = (t - dot(e, d1) / g).clamp(0.0, 1.0);
            }
        }
        if worst.0 <= tol {
            break;
        }
    }
    if worst.0 <= tol || depth == 0 || n < 8 {
        out.extend([Node::off_cubic(c1.x, c1.y), Node::off_cubic(c2.x, c2.y), Node::on(b.x, b.y, NodeKind::Corner)]);
        return;
    }
    let k = worst.1.clamp(3, n - 4);
    let r = 4.min(k).min(n - 1 - k);
    let t = p[k - r].sub(p[k + r]).norm();
    fit(&p[..=k], t0, t, tol, depth - 1, out);
    if let Some(l) = out.last_mut() {
        l.kind = NodeKind::Smooth;
    }
    fit(&p[k..], t.scale(-1.0), t1, tol, depth - 1, out);
}

/// Pixels cut corners off: put each one where its two sides meet.
fn sharpen(p: &mut [Pt], marks: &[usize]) {
    let n = p.len();
    if n < 16 {
        return;
    }
    for &i in marks {
        let at = |k: i64| p[(i as i64 + k).rem_euclid(n as i64) as usize];
        let ((a, b), (c, d)) = ((at(-6), at(-2)), (at(6), at(2)));
        let (u, v) = (b.sub(a), d.sub(c));
        let cross = u.x * v.y - u.y * v.x;
        if cross.abs() < 1e-3 {
            continue;
        }
        let w = c.sub(a);
        let x = a.add(u.scale((w.x * v.y - w.y * v.x) / cross));
        if x.dist(at(0)) < 1.6 {
            p[(i + n - 1) % n] = b.lerp(x, 0.5);
            p[(i + 1) % n] = d.lerp(x, 0.5);
            p[i] = x;
        }
    }
}

/// Smooth curves along `level` of a soft picture, in pixels, y down, accurate to `tol`.
pub(crate) fn smooth_outlines(b: &Bitmap, level: f32, tol: f32) -> Vec<Contour> {
    loops(b, level).iter().filter_map(|p| outline(p, tol, false)).collect()
}

/// Curves along the points `p`; with `sharp`, its corners stay corners.
fn outline(p: &[Pt], tol: f32, sharp: bool) -> Option<Contour> {
    let n = p.len();
    let mut p = p.to_vec();
    let mut marks = if sharp { corners(&p) } else { bends(&p) };
    sharpen(&mut p, &marks);
    let p = &p[..];
    let smooth = !sharp || marks.is_empty();
    if marks.is_empty() {
        // No corner: start and split at the extremes, where font outlines want nodes.
        let by = |f: &dyn Fn(Pt) -> f32| (0..n).max_by(|&a, &b| f(p[a]).total_cmp(&f(p[b]))).unwrap_or(0);
        marks = vec![by(&|q| q.x), by(&|q| -q.x), by(&|q| q.y), by(&|q| -q.y)];
        marks.sort_unstable();
        marks.dedup();
    }
    let tangent = |i: usize, dir: i64| {
        let r = 4.min(n / 4).max(1) as i64;
        let at = |k: i64| p[(i as i64 + k).rem_euclid(n as i64) as usize];
        if smooth { at(dir * r).sub(at(-dir * r)).norm() } else { at(dir * r).sub(at(0)).norm() }
    };
    let mut nodes = Vec::new();
    for (k, &from) in marks.iter().enumerate() {
        let to = marks[(k + 1) % marks.len()];
        let count = (to + n - from - 1) % n + 2;
        let part: Vec<Pt> = (0..count).map(|i| p[(from + i) % n]).collect();
        fit(&part, tangent(from, 1), tangent(to, -1), tol, 8, &mut nodes);
        if let (true, Some(l)) = (smooth, nodes.last_mut()) {
            l.kind = NodeKind::Smooth;
        }
    }
    // The last node closes onto the first corner: start there.
    let last = nodes.pop()?;
    nodes.insert(0, last);
    (nodes.len() > 2).then(|| Contour::new(nodes, true))
}

/// Trace the ink of an image. The drawing is scaled so that its ink reaches from `bottom` to
/// `top` in font units, and starts at x = 0. `detail` is the allowed deviation in pixels.
pub fn trace(b: &Bitmap, bottom: f32, top: f32, detail: f32) -> Result<Vec<Contour>, String> {
    let paths = loops(b, 127.5);
    let all = || paths.iter().flatten();
    let (x0, y0, y1) = all().fold((f32::MAX, f32::MAX, f32::MIN), |m, p| (m.0.min(p.x), m.1.min(p.y), m.2.max(p.y)));
    if paths.is_empty() || y1 - y0 < 1.0 {
        return Err("the image has no dark shapes to trace".into());
    }
    if paths.len() > 2000 {
        return Err(format!("the image has {} separate shapes: clean it up first", paths.len()));
    }
    let k = (top - bottom) / (y1 - y0);
    let mut out: Vec<Contour> = paths.iter().filter_map(|p| outline(p, detail.max(0.1), true)).collect();
    for n in out.iter_mut().flat_map(|c| c.nodes.iter_mut()) {
        n.pt = Pt::new(((n.pt.x - x0) * k).round(), (bottom + (y1 - n.pt.y) * k).round());
    }
    crate::contour_ops::correct_direction(&mut out, false);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ink where `f` is true, with 4x4 samples per pixel.
    fn draw(w: usize, h: usize, f: impl Fn(f32, f32) -> bool) -> Bitmap {
        let ink = (0..w * h)
            .map(|i| {
                let hits = (0..16).filter(|s| f((i % w) as f32 + (s % 4) as f32 * 0.25 + 0.125, (i / w) as f32 + (s / 4) as f32 * 0.25 + 0.125)).count();
                (hits * 255 / 16) as u8
            })
            .collect();
        Bitmap { width: w, height: h, ink }
    }

    #[test]
    fn a_ring_becomes_two_smooth_contours() {
        let b = draw(120, 120, |x, y| {
            let r = ((x - 60.0).powi(2) + (y - 60.0).powi(2)).sqrt();
            (25.0..=50.0).contains(&r)
        });
        let c = trace(&b, 0.0, 1000.0, 0.5).unwrap();
        assert_eq!(c.len(), 2);
        assert!(c.iter().all(|c| c.nodes.len() <= 24), "{:?}", c.iter().map(|c| c.nodes.len()).collect::<Vec<_>>());
        let area: f32 = c.iter().map(crate::geometry::signed_area).sum::<f32>().abs();
        let want = std::f32::consts::PI * (500.0f32.powi(2) - 250.0f32.powi(2));
        assert!((area - want).abs() / want < 0.01, "{} {}", area, want);
    }

    #[test]
    fn a_rectangle_keeps_four_corners() {
        let b = draw(80, 60, |x, y| (10.0..70.0).contains(&x) && (10.0..50.0).contains(&y));
        let c = trace(&b, 0.0, 400.0, 0.5).unwrap();
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].nodes.len(), 4, "{:?}", c[0].nodes);
    }

    #[test]
    fn our_own_png_reads_back_and_junk_is_refused() {
        let img = crate::proof::Image { width: 3, height: 2, pixels: vec![255, 0, 255, 0, 255, 128], rgba: Vec::new() };
        let b = read_image(&crate::proof::encode_png(&img)).unwrap();
        assert_eq!((b.width, b.height, b.ink), (3, 2, vec![0, 255, 0, 255, 0, 127]));
        assert!(read_image(b"\x89PNG....").is_err());
        assert!(read_image(b"GIF89a").is_err());
    }
}
