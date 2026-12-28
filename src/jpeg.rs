//! Reads JPEG pictures, baseline and progressive, with one, three or four colour channels.

/// Zigzag order of the 64 values of a block.
const ZIGZAG: [u8; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20, 13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59, 52, 45, 38,
    31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

#[derive(Clone, Default)]
struct Huffman {
    /// First code, first place in `values` and number of codes, by length.
    lengths: [(u32, usize, u32); 17],
    values: Vec<u8>,
}

impl Huffman {
    fn new(counts: &[u8], values: &[u8]) -> Huffman {
        let (mut lengths, mut code, mut at) = ([(0, 0, 0); 17], 0u32, 0);
        for (i, &n) in counts.iter().enumerate() {
            lengths[i + 1] = (code, at, n as u32);
            code = (code + n as u32) << 1;
            at += n as usize;
        }
        Huffman { lengths, values: values.to_vec() }
    }
}

struct Channel {
    id: u8,
    /// Blocks of this channel in a unit of the picture, across and down.
    h: usize,
    v: usize,
    table: usize,
    /// Blocks in a row and rows of them, whole units.
    across: usize,
    down: usize,
    blocks: Vec<[i16; 64]>,
}

/// The bits of one scan. Past the end it gives zeros, so a file cut short shows what is there.
struct Bits<'a> {
    d: &'a [u8],
    at: usize,
    hold: u32,
    n: u32,
    /// Bytes asked for past the end.
    dry: u32,
}

impl Bits<'_> {
    fn bit(&mut self) -> u32 {
        if self.n == 0 {
            let b = self.d.get(self.at).copied().unwrap_or(0xFF);
            if b == 0xFF && self.d.get(self.at + 1) != Some(&0) {
                (self.hold, self.dry) = (0, self.dry + 1); // a marker: wait in front of it
            } else {
                self.at += if b == 0xFF { 2 } else { 1 };
                self.hold = b as u32;
            }
            self.n = 8;
        }
        self.n -= 1;
        (self.hold >> self.n) & 1
    }

    fn bits(&mut self, n: u32) -> i32 {
        (0..n).fold(0, |v, _| (v << 1) | self.bit() as i32)
    }

    /// A number of `n` bits, where the lower half stands for the negative ones.
    fn number(&mut self, n: u32) -> i32 {
        if n == 0 {
            return 0;
        }
        let v = self.bits(n);
        if v < 1 << (n - 1) { v - (1 << n) + 1 } else { v }
    }

    fn symbol(&mut self, h: &Huffman) -> Option<u8> {
        let mut code = 0;
        for &(first, at, count) in &h.lengths[1..] {
            code = (code << 1) | self.bit();
            if code >= first && code - first < count {
                return h.values.get(at + (code - first) as usize).copied();
            }
        }
        None
    }
}

/// What a scan holds: values `from..=to` of each block, in steps of `1 << low`; `high` is the
/// step before in a scan that refines.
struct Scan {
    from: usize,
    to: usize,
    high: u32,
    low: u32,
}

/// Reads the part of one block that is in this scan.
fn block(b: &mut Bits, s: &Scan, dc: &Huffman, ac: &Huffman, last: &mut i32, run: &mut i32, out: &mut [i16; 64]) -> Option<()> {
    let mut k = s.from;
    if k == 0 {
        if s.high == 0 {
            let n = b.symbol(dc)?;
            *last = last.wrapping_add(b.number(n.min(16) as u32));
            out[0] = (*last << s.low) as i16;
        } else if b.bit() == 1 {
            out[0] |= 1 << s.low;
        }
        k = 1;
    }
    if s.to == 0 {
        return Some(());
    }
    let one = 1i16 << s.low;
    // Refines a value that is there already.
    let refine = |b: &mut Bits, v: &mut i16| {
        if b.bit() == 1 && *v & one == 0 {
            *v += if *v > 0 { one } else { -one };
        }
    };
    if *run > 0 {
        *run -= 1;
        if s.high > 0 {
            for z in &ZIGZAG[k..=s.to] {
                if out[*z as usize] != 0 {
                    refine(b, &mut out[*z as usize]);
                }
            }
        }
        return Some(());
    }
    while k <= s.to {
        let rs = b.symbol(ac)?;
        let (mut zeros, size) = ((rs >> 4) as i32, (rs & 15) as u32);
        let mut value = 0;
        if size > 0 {
            value = if s.high == 0 { b.number(size) << s.low } else if b.bit() == 1 { one as i32 } else { -(one as i32) };
        } else if zeros < 15 {
            // The rest of this block and of some that follow is empty.
            *run = (1 << zeros) - 1 + b.bits(zeros as u32);
            if s.high == 0 {
                return Some(());
            }
            zeros = 64;
        }
        if s.high == 0 {
            k += zeros as usize;
            if k > s.to {
                return Some(());
            }
        } else {
            while k <= s.to {
                let v = &mut out[ZIGZAG[k] as usize];
                if *v != 0 {
                    refine(b, v);
                } else if zeros == 0 {
                    break;
                } else {
                    zeros -= 1;
                }
                k += 1;
            }
            if k > s.to {
                return Some(());
            }
        }
        if size > 0 {
            out[ZIGZAG[k] as usize] = value as i16;
        }
        k += 1;
    }
    Some(())
}

/// The 8 by 8 pixels of a block. `wave[x][u]` is the cosine table.
fn pixels(b: &[i16; 64], q: &[u16; 64], wave: &[[f32; 8]; 8]) -> [u8; 64] {
    let mut mid = [0f32; 64];
    for v in 0..8 {
        let row: [f32; 8] = std::array::from_fn(|u| b[v * 8 + u] as f32 * q[v * 8 + u] as f32);
        if row.iter().any(|c| *c != 0.0) {
            for x in 0..8 {
                mid[v * 8 + x] = (0..8).map(|u| row[u] * wave[x][u]).sum();
            }
        }
    }
    std::array::from_fn(|i| ((0..8).map(|v| mid[v * 8 + i % 8] * wave[i / 8][v]).sum::<f32>() + 128.5).clamp(0.0, 255.0) as u8)
}

/// Width and height, without reading the pixels.
pub(crate) fn size(d: &[u8]) -> Option<(usize, usize)> {
    let mut at = 2;
    while d.starts_with(&[0xFF, 0xD8]) {
        let (m, body, next) = segment(d, at)?;
        if matches!(m, 0xC0..=0xC2) {
            let be = |i: usize| Some(u16::from_be_bytes([*body.get(i)?, *body.get(i + 1)?]) as usize);
            return Some((be(3)?, be(1)?)).filter(|s| s.0 > 0 && s.1 > 0);
        }
        at = next;
    }
    None
}

/// The marker at or after `at`, what it holds and where the next part starts.
fn segment(d: &[u8], mut at: usize) -> Option<(u8, &[u8], usize)> {
    loop {
        // Fill bytes, and what is left of a scan.
        while *d.get(at)? != 0xFF || matches!(*d.get(at + 1)?, 0 | 0xFF | 0xD0..=0xD7) {
            at += 1;
        }
        let m = d[at + 1];
        if m == 0xD9 {
            return Some((m, &[], at + 2));
        }
        if m == 0xD8 || m == 1 {
            at += 2;
            continue;
        }
        let n = u16::from_be_bytes([*d.get(at + 2)?, *d.get(at + 3)?]) as usize;
        return Some((m, d.get(at + 4..at + 2 + n)?, at + 2 + n));
    }
}

/// The picture as RGBA with its width and height; `None` past `limit` pixels, or for a kind
/// that is not read here (arithmetic coding, 12 bits, lossless).
pub(crate) fn rgba(d: &[u8], limit: usize) -> Option<(usize, usize, Vec<u8>)> {
    let (w, h) = size(d)?;
    if w.checked_mul(h)? > limit {
        return None;
    }
    let mut quant = [[1u16; 64]; 4];
    let mut tables = vec![Huffman::default(); 8];
    let mut channels: Vec<Channel> = Vec::new();
    let (mut progressive, mut restart, mut adobe) = (false, 0usize, None);
    let (mut most_h, mut most_v) = (1, 1);
    // Each scan goes over all blocks: enough for real files, and an end for hostile ones.
    let (mut at, mut scans) = (2, 0);
    while let Some((m, body, next)) = segment(d, at) {
        at = next;
        match m {
            0xDB => {
                let mut p = body;
                while let Some((&head, rest)) = p.split_first() {
                    let wide = (head >> 4 != 0) as usize + 1;
                    let (values, more) = (rest.get(..64 * wide)?, &rest[64 * wide..]);
                    for (z, v) in ZIGZAG.iter().zip(values.chunks(wide)) {
                        quant[(head & 3) as usize][*z as usize] = v.iter().fold(0, |a, b| a << 8 | *b as u16);
                    }
                    p = more;
                }
            }
            0xC4 => {
                let mut p = body;
                while p.len() > 17 {
                    let n: usize = p[1..17].iter().map(|c| *c as usize).sum();
                    tables[((p[0] >> 4 & 1) * 4 + (p[0] & 3)) as usize] = Huffman::new(&p[1..17], p.get(17..17 + n)?);
                    p = &p[17 + n..];
                }
            }
            0xC0..=0xC2 => {
                if !channels.is_empty() || *body.first()? != 8 {
                    return None;
                }
                progressive = m == 0xC2;
                for c in body.get(6..6 + 3 * *body.get(5)? as usize)?.chunks(3) {
                    let (ch, cv) = ((c[1] >> 4) as usize, (c[1] & 15) as usize);
                    if !(1..=4).contains(&ch) || !(1..=4).contains(&cv) {
                        return None;
                    }
                    (most_h, most_v) = (most_h.max(ch), most_v.max(cv));
                    channels.push(Channel { id: c[0], h: ch, v: cv, table: (c[2] & 3) as usize, across: 0, down: 0, blocks: Vec::new() });
                }
                if !matches!(channels.len(), 1 | 3 | 4) {
                    return None;
                }
                for c in &mut channels {
                    (c.across, c.down) = (w.div_ceil(8 * most_h) * c.h, h.div_ceil(8 * most_v) * c.v);
                    c.blocks = vec![[0; 64]; c.across * c.down];
                }
            }
            0xC3 | 0xC5..=0xC7 | 0xC9..=0xCF => return None,
            0xDD => restart = u16::from_be_bytes([*body.first()?, *body.get(1)?]) as usize,
            0xEE if body.starts_with(b"Adobe") => adobe = body.get(11).copied(),
            0xDA => {
                scans += 1;
                if channels.is_empty() || scans > 64 {
                    break;
                }
                let n = *body.first()? as usize;
                let part: Vec<(usize, usize, usize)> = body.get(1..1 + 2 * n)?.chunks(2).filter_map(|c| Some((channels.iter().position(|x| x.id == c[0])?, (c[1] >> 4 & 3) as usize, 4 + (c[1] & 3) as usize))).collect();
                let tail = body.get(1 + 2 * n..4 + 2 * n)?;
                let s = if progressive { Scan { from: tail[0] as usize, to: tail[1] as usize, high: (tail[2] >> 4) as u32, low: (tail[2] & 15) as u32 } } else { Scan { from: 0, to: 63, high: 0, low: 0 } };
                if s.from > s.to || s.to > 63 || s.low > 13 || part.is_empty() || part.len() != n {
                    return None;
                }
                let mut b = Bits { d, at, hold: 0, n: 0, dry: 0 };
                let (mut last, mut run) = ([0i32; 4], 0);
                // One channel alone has only the blocks that show; several come unit by unit.
                let alone = (n == 1).then(|| &channels[part[0].0]).map(|c| ((w * c.h).div_ceil(8 * most_h), (h * c.v).div_ceil(8 * most_v)));
                let (units, rows) = alone.unwrap_or((w.div_ceil(8 * most_h), h.div_ceil(8 * most_v)));
                'scan: for i in 0..units * rows {
                    if restart > 0 && i > 0 && i % restart == 0 {
                        // On to the restart marker, which must be near.
                        b.n = 0;
                        while b.d.get(b.at).is_some_and(|c| *c != 0xFF) || b.d.get(b.at + 1) == Some(&0) {
                            b.at += 1;
                        }
                        if !matches!(b.d.get(b.at + 1), Some(0xD0..=0xD7)) {
                            break;
                        }
                        (b.at, b.dry) = (b.at + 2, 0);
                        (last, run) = ([0; 4], 0);
                    }
                    if b.dry > 8 {
                        break;
                    }
                    for &(c, dc, ac) in &part {
                        let ch = &mut channels[c];
                        let (nh, nv) = if alone.is_some() { (1, 1) } else { (ch.h, ch.v) };
                        for j in 0..nh * nv {
                            let place = (i / units * nv + j / nh) * ch.across + i % units * nh + j % nh;
                            // A damaged scan ends here; what came before stays.
                            if block(&mut b, &s, &tables[dc], &tables[ac], &mut last[c], &mut run, &mut ch.blocks[place]).is_none() {
                                break 'scan;
                            }
                        }
                    }
                }
                at = b.at;
            }
            0xD9 => break,
            _ => {}
        }
    }
    if channels.is_empty() || scans == 0 {
        return None;
    }
    let wave: [[f32; 8]; 8] = std::array::from_fn(|x| std::array::from_fn(|u| ((2 * x + 1) as f32 * u as f32 * std::f32::consts::PI / 16.0).cos() * if u == 0 { 0.125f32.sqrt() } else { 0.5 }));
    let planes: Vec<Vec<u8>> = channels
        .iter()
        .map(|c| {
            let mut out = vec![0u8; c.blocks.len() * 64];
            for (i, b) in c.blocks.iter().enumerate() {
                let (x, y) = (i % c.across * 8, i / c.across * 8);
                for (r, line) in pixels(b, &quant[c.table], &wave).chunks(8).enumerate() {
                    let to = (y + r) * c.across * 8 + x;
                    out[to..to + 8].copy_from_slice(line);
                }
            }
            out
        })
        .collect();
    // Smaller channels are blended between their pixels, which lie in the middle of what they cover.
    let sample = |k: usize, x: usize, y: usize| -> f32 {
        let c = &channels[k];
        let (row, all) = (c.across * 8, planes[k].len() / (c.across * 8));
        if c.h == most_h && c.v == most_v {
            return planes[k][y * row + x] as f32;
        }
        let place = |v: usize, part: usize, most: usize, n: usize| {
            let f = ((v as f32 + 0.5) * part as f32 / most as f32 - 0.5).clamp(0.0, (n - 1) as f32);
            (f as usize, (f as usize + 1).min(n - 1), f.fract())
        };
        let (x0, x1, tx) = place(x, c.h, most_h, (w * c.h).div_ceil(most_h).min(row));
        let (y0, y1, ty) = place(y, c.v, most_v, (h * c.v).div_ceil(most_v).min(all));
        let p = |x: usize, y: usize| planes[k][y * row + x] as f32;
        let (top, low) = (p(x0, y0) + (p(x1, y0) - p(x0, y0)) * tx, p(x0, y1) + (p(x1, y1) - p(x0, y1)) * tx);
        top + (low - top) * ty
    };
    let ids: Vec<u8> = channels.iter().map(|c| c.id).collect();
    let direct = adobe.map_or(ids == *b"RGB" || ids.len() == 4, |t| t == 0);
    let mut out = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        for x in 0..w {
            let a = sample(0, x, y);
            let mut rgb = [a; 3];
            if channels.len() > 1 {
                let (b, c) = (sample(1, x, y), sample(2, x, y));
                rgb = if direct { [a, b, c] } else { [a + 1.402 * (c - 128.0), a - 0.344_136 * (b - 128.0) - 0.714_136 * (c - 128.0), a + 1.772 * (b - 128.0)] };
            }
            if channels.len() == 4 {
                // Four inks. Adobe writes them the other way round.
                let k = sample(3, x, y);
                rgb = rgb.map(|v| if adobe.is_some() { v.clamp(0.0, 255.0) * k / 255.0 } else { (255.0 - v.clamp(0.0, 255.0)) * (255.0 - k) / 255.0 });
            }
            out.extend(rgb.map(|v| (v + 0.5).clamp(0.0, 255.0) as u8));
            out.push(255);
        }
    }
    Some((w, h, out))
}

#[cfg(test)]
mod tests {
    /// 18 by 10 pixels: the left half red, on the right blue over almost white.
    const BASELINE: &str = "ffd8ffe000104a46494600010100000100010000ffdb0043000302020302020303030304030304050805050404050a070706080c0a0c0c0b0a0b0b0d0e12100d0e110e0b0b1016101113141515150c0f171816141812141514ffdb00430103040405040509050509140d0b0d1414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414ffc0001108000a001203011100021101031101ffc40017000100030000000000000000000000000007050609ffc40025100001020501090000000000000000000001030400020506071109193741557694b4d4ffc400190100020301000000000000000000000000050804060907ffc4002e110000050202050d0000000000000000000001020304051106210715174191223335515253617173b1b2d1d2ffda000c03010002110311003f00148e6e1fb0df6f6cf3c8d7ad029970b1ad5ae932abb549fa09b874e4292a6ac827944c037204c04c35d091af330e2d0b4874a85498915c6dc3521b424ec49b5d29223b72cb2cba8679628a34876bd3dc4a8ac6f3a7bf7ad5e0243766e50ebd68f98ebe6839b4da3f74ef04fec56351c9ed2789fd000847869a0d7ac1fc15c7fdbf4ff5938bfc6e61bf22f6091e21e9999eab9f33176892000fffd9";
    /// The same, progressive, with the colours at half size.
    const PROGRESSIVE: &str = "ffd8ffe000104a46494600010100000100010000ffdb0043000302020302020303030304030304050805050404050a070706080c0a0c0c0b0a0b0b0d0e12100d0e110e0b0b1016101113141515150c0f171816141812141514ffdb00430103040405040509050509140d0b0d1414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414ffc2001108000a001203012200021101031101ffc40017000003010000000000000000000000000000060807ffc400160101010100000000000000000000000000070306ffda000c03010002100310000001497847af66818114c1aa31ffc4001b10000201050000000000000000000000000005040307101735ffda000801010001050223dbc633686b369847c53fffc4001a110002020300000000000000000000000000030102061451ffda0008010301013f01cb5556a1516e9a6a3fffc4001d110000050500000000000000000000000000010203040516415191ffda0008010201013f01a3cf7a02d4a6722e29db2e0fffc400211000010204070000000000000000000000020103000410110533748292b2d2ffda0008010100063f0286e601e95407450d1088af65db19f29ccbcd30fd3b7d529fffc400191000020301000000000000000000000000011100202151ffda0008010100013f2188b6364030fadada41ffda000c03010002000300000010bcefffc4001911000203010000000000000000000000000001416191b1ffda0008010301013f108f17e15bd3ffc40018110100030100000000000000000000000001001141f1ffda0008010201013f106b4100d97b3889ffc4001810010100030000000000000000000000000111002041ffda0008010100013f10c278ee20c808002c52f5d4082fffd9";

    #[test]
    fn baseline_and_progressive_pictures_are_read() {
        for (text, near) in [(BASELINE, 12), (PROGRESSIVE, 40)] {
            let d = crate::color_fonts::unhex(text);
            let (w, h, px) = super::rgba(&d, 1000).unwrap();
            assert_eq!((w, h, super::size(&d)), (18, 10, Some((18, 10))));
            let at = |x: usize, y: usize, want: [i32; 3]| (0..3).all(|c| (px[(y * 18 + x) * 4 + c] as i32 - want[c]).abs() <= near);
            assert!(at(3, 5, [220, 30, 40]) && at(14, 1, [20, 60, 230]) && at(14, 8, [250; 3]), "{:?}", &px[..16]);
            assert!(super::rgba(&d, 100).is_none());
            // One that is cut short shows what came; none of the damaged ones stops the program.
            assert!(super::rgba(&d[..d.len() - 4], 1000).is_some());
            crate::damaged_files::spoil(&d, 3000, |d| {
                super::rgba(d, 10_000);
            });
        }
    }
}
