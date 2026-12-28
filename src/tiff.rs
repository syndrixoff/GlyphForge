//! Reads TIFF pictures: strips and tiles, plain, PackBits, LZW and deflate, in grey, colour or
//! with a palette. Only the first picture of a file is read.

use std::collections::BTreeMap;

struct File<'a> {
    d: &'a [u8],
    little: bool,
    /// Kind, count and place of the values of each tag.
    tags: BTreeMap<u16, (u16, usize, usize)>,
}

impl<'a> File<'a> {
    fn open(d: &'a [u8]) -> Option<File<'a>> {
        let little = match d.get(..4)? {
            [b'I', b'I', 42, 0] => true,
            [b'M', b'M', 0, 42] => false,
            _ => return None,
        };
        let mut f = File { d, little, tags: BTreeMap::new() };
        let dir = f.number(4, 4)?;
        for i in 0..f.number(dir, 2)? {
            let e = dir.checked_add(2 + 12 * i)?;
            let (tag, kind, count) = (f.number(e, 2)? as u16, f.number(e + 2, 2)? as u16, f.number(e + 4, 4)?);
            let n = match kind {
                1 | 7 => 1,
                3 => 2,
                4 => 4,
                _ => continue,
            };
            let at = if count.checked_mul(n)? <= 4 { e + 8 } else { f.number(e + 8, 4)? };
            if at.checked_add(count * n)? <= d.len() {
                f.tags.insert(tag, (n as u16, count, at));
            }
        }
        Some(f)
    }

    fn number(&self, at: usize, n: usize) -> Option<usize> {
        let b = self.d.get(at..at.checked_add(n)?)?;
        let add = |v: usize, b: &u8| v << 8 | *b as usize;
        Some(if self.little { b.iter().rev().fold(0, add) } else { b.iter().fold(0, add) })
    }

    fn list(&self, tag: u16) -> Vec<usize> {
        let Some(&(n, count, at)) = self.tags.get(&tag) else { return Vec::new() };
        (0..count).filter_map(|i| self.number(at + i * n as usize, n as usize)).collect()
    }

    fn one(&self, tag: u16, other: usize) -> usize {
        self.list(tag).first().copied().unwrap_or(other)
    }

    fn size(&self) -> Option<(usize, usize)> {
        Some((self.one(256, 0), self.one(257, 0))).filter(|s| s.0 > 0 && s.1 > 0)
    }
}

fn pack_bits(d: &[u8], limit: usize) -> Vec<u8> {
    let (mut out, mut at) = (Vec::new(), 0);
    while let (Some(&n), true) = (d.get(at), out.len() < limit) {
        let n = n as i8;
        at += 1;
        if n >= 0 {
            let end = (at + n as usize + 1).min(d.len());
            out.extend(&d[at..end]);
            at = end;
        } else if n != -128 {
            let Some(&b) = d.get(at) else { break };
            out.resize(out.len() + (1 - n as isize) as usize, b);
            at += 1;
        }
    }
    out
}

/// LZW as TIFF has it: the highest bit first, codes a step wider one code early.
fn lzw(d: &[u8], limit: usize) -> Vec<u8> {
    // Each entry is a piece of what is out already: where it starts and its length.
    let (mut out, mut table): (Vec<u8>, Vec<(usize, usize)>) = (Vec::new(), Vec::new());
    let (mut last, mut width, mut hold, mut bits): (Option<(usize, usize)>, u32, u32, u32) = (None, 9, 0, 0);
    for &b in d {
        (hold, bits) = (hold << 8 | b as u32, bits + 8);
        if bits < width {
            continue;
        }
        bits -= width;
        let code = (hold >> bits) as usize & ((1 << width) - 1);
        hold &= (1 << bits) - 1;
        if code == 257 || out.len() >= limit {
            break;
        }
        if code == 256 {
            table.clear();
            (last, width) = (None, 9);
            continue;
        }
        let start = out.len();
        // The new entry is the last piece and the byte after it, which this code writes.
        if let (Some((at, n)), true) = (last, table.len() < 4096 - 258) {
            table.push((at, n + 1));
        }
        if code < 256 {
            out.push(code as u8);
        } else {
            let Some(&(at, n)) = table.get(code - 258) else { break };
            for i in at..at + n {
                out.push(out[i]);
            }
        }
        last = Some((start, out.len() - start));
        // The number the next entry gets decides, one before it would need the room.
        width = match table.len() + 258 {
            0..=510 => 9,
            511..=1022 => 10,
            1023..=2046 => 11,
            _ => 12,
        };
    }
    out
}

/// Width and height, without reading the pixels.
pub(crate) fn size(d: &[u8]) -> Option<(usize, usize)> {
    File::open(d)?.size()
}

/// The picture as RGBA with its width and height; `None` past `limit` pixels, or for a kind
/// that is not read here (fax and JPEG packing, Lab colours, floating point).
pub(crate) fn rgba(d: &[u8], limit: usize) -> Option<(usize, usize, Vec<u8>)> {
    let f = File::open(d)?;
    let (w, h) = f.size()?;
    let (ch, depth) = (f.one(277, 1), f.one(258, 1));
    let (kind, packing) = (f.one(262, 1), f.one(259, 1));
    let least = match kind {
        0 | 1 | 3 => 1,
        2 => 3,
        5 => 4,
        _ => return None,
    };
    if w.checked_mul(h)? > limit || !(least..=8).contains(&ch) || !matches!(depth, 1 | 2 | 4 | 8 | 16) || f.list(258).iter().any(|b| *b != depth) || f.one(339, 1) != 1 || f.one(266, 1) != 1 {
        return None;
    }
    let tiles = f.tags.contains_key(&322);
    // Parts of the picture: tiles, or strips as wide as it is.
    let (tw, th) = if tiles { (f.one(322, 0), f.one(323, 0)) } else { (w, f.one(278, h).min(h)) };
    if tw == 0 || th == 0 || tw.checked_mul(th)? > limit.max(1 << 16) {
        return None;
    }
    // Channels one after the other in a pixel, or each in parts of its own.
    let planes = if f.one(284, 1) == 2 { ch } else { 1 };
    let inside = ch / planes;
    let (across, down) = (w.div_ceil(tw), h.div_ceil(th));
    let (starts, lengths) = if tiles { (f.list(324), f.list(325)) } else { (f.list(273), f.list(279)) };
    let steps = f.one(317, 1) == 2 && depth >= 8;
    let row = (tw * inside * depth).div_ceil(8);
    let mut all = vec![0u16; w * h * ch];
    for part in 0..across.checked_mul(down)?.checked_mul(planes)?.min(starts.len()) {
        let from = d.get(starts[part]..)?;
        let from = &from[..lengths.get(part).copied().unwrap_or(from.len()).min(from.len())];
        let want = row * th;
        let mut raw = match packing {
            1 => from[..want.min(from.len())].to_vec(),
            5 => lzw(from, want),
            8 | 32946 => {
                let lines = th.min(h - part % (across * down) / across * th);
                crate::trace::inflate(from.get(2..)?, want).or_else(|| crate::trace::inflate(&from[2..], row * lines))?
            }
            32773 => pack_bits(from, want),
            _ => return None,
        };
        raw.resize(want, 0);
        let (plane, place) = (part / (across * down), part % (across * down));
        let (left, top) = (place % across * tw, place / across * th);
        for (y, line) in raw.chunks(row).enumerate().take(h - top) {
            let mut before = vec![0u16; inside];
            for x in 0..tw {
                for c in 0..inside {
                    let k = x * inside + c;
                    let mut v = match depth {
                        8 => line[k] as u16,
                        16 => if f.little { u16::from_le_bytes([line[k * 2], line[k * 2 + 1]]) } else { u16::from_be_bytes([line[k * 2], line[k * 2 + 1]]) },
                        _ => (line[k * depth / 8] as u16 >> (8 - depth - k * depth % 8)) & ((1 << depth) - 1),
                    };
                    // Each value may be written as the step from the pixel before.
                    if steps {
                        v = v.wrapping_add(before[c]);
                        v = if depth == 8 { v & 255 } else { v };
                        before[c] = v;
                    }
                    if left + x < w {
                        all[((top + y) * w + left + x) * ch + plane + c] = v;
                    }
                }
            }
        }
    }
    let palette = f.list(320);
    let most = ((1u32 << depth) - 1) as f32;
    // 1: colours already multiplied by it, 2: not.
    let alpha = f.list(338).iter().position(|e| matches!(e, 1 | 2)).map(|i| (ch - f.list(338).len().min(ch) + i, f.list(338)[i] == 1)).filter(|a| a.0 >= least && a.0 < ch);
    let mut out = Vec::with_capacity(w * h * 4);
    for p in all.chunks(ch) {
        let v = |c: usize| p[c] as f32 / most;
        let mut rgb = match kind {
            0 => [1.0 - v(0); 3],
            1 => [v(0); 3],
            2 => [v(0), v(1), v(2)],
            5 => [0, 1, 2].map(|c| (1.0 - v(c)) * (1.0 - v(3))),
            _ => [0, 1, 2].map(|c| palette.get((c << depth) + p[0] as usize).copied().unwrap_or(0) as f32 / 65535.0),
        };
        let a = alpha.map_or(1.0, |(c, _)| v(c));
        if alpha.is_some_and(|x| x.1) && a > 0.0 {
            rgb = rgb.map(|c| c / a);
        }
        out.extend(rgb.map(|c| (c * 255.0 + 0.5).clamp(0.0, 255.0) as u8));
        out.push((a * 255.0 + 0.5) as u8);
    }
    Some((w, h, out))
}

#[cfg(test)]
mod tests {
    /// 18 by 10 pixels: the left half red, on the right blue over almost white. LZW and PackBits.
    const PICTURES: [&str; 2] = [
        "49492a0072000000803703c288141207058441e15061405078e6874421f118a44e2d1273426191a8e42e2b188fc862f1d8dc2e49229045e51249649a0728984aa1f2d92cd60b3194ce623349e40df53fa05068543a1cf66d0ba25269540a34d2974fa2cba8f53a85567f4da9416ad55808000a0000010300010000001200000001010300010000000a0000000201030003000000f000000003010300010000000500000006010300010000000200000011010400010000000800000015010300010000000300000016010300010000000a0000001701040001000000690000001c010300010000000100000000000000080008000800",
        "49492a00b201000035dc1e28dc1e28dc1e28dc1e28dc1e28dc1e28dc1e28dc1e28dc1e28143ce6143ce6143ce6143ce6143ce6143ce6143ce6143ce6143ce635dc1e28dc1e28dc1e28dc1e28dc1e28dc1e28dc1e28dc1e28dc1e28143ce6143ce6143ce6143ce6143ce6143ce6143ce6143ce6143ce635dc1e28dc1e28dc1e28dc1e28dc1e28dc1e28dc1e28dc1e28dc1e28143ce6143ce6143ce6143ce6143ce6143ce6143ce6143ce6143ce635dc1e28dc1e28dc1e28dc1e28dc1e28dc1e28dc1e28dc1e28dc1e28143ce6143ce6143ce6143ce6143ce6143ce6143ce6143ce6143ce635dc1e28dc1e28dc1e28dc1e28dc1e28dc1e28dc1e28dc1e28dc1e28143ce6143ce6143ce6143ce6143ce6143ce6143ce6143ce6143ce61adc1e28dc1e28dc1e28dc1e28dc1e28dc1e28dc1e28dc1e28dc1e28e6fa1adc1e28dc1e28dc1e28dc1e28dc1e28dc1e28dc1e28dc1e28dc1e28e6fa1adc1e28dc1e28dc1e28dc1e28dc1e28dc1e28dc1e28dc1e28dc1e28e6fa1adc1e28dc1e28dc1e28dc1e28dc1e28dc1e28dc1e28dc1e28dc1e28e6fa1adc1e28dc1e28dc1e28dc1e28dc1e28dc1e28dc1e28dc1e28dc1e28e6fa000a0000010300010000001200000001010300010000000a00000002010300030000003002000003010300010000000580000006010300010000000200000011010400010000000800000015010300010000000300000016010300010000000a0000001701040001000000a90100001c010300010000000100000000000000080008000800",
    ];

    #[test]
    fn packed_pictures_are_read() {
        for text in PICTURES {
            let d = crate::color_fonts::unhex(text);
            let (w, h, px) = super::rgba(&d, 1000).unwrap();
            assert_eq!((w, h, super::size(&d)), (18, 10, Some((18, 10))));
            let at = |x: usize, y: usize| &px[(y * 18 + x) * 4..][..4];
            assert_eq!((at(3, 5), at(14, 1), at(14, 8)), (&[220, 30, 40, 255][..], &[20, 60, 230, 255][..], &[250, 250, 250, 255][..]));
            assert!(super::rgba(&d, 100).is_none());
            crate::damaged_files::spoil(&d, 3000, |d| {
                super::rgba(d, 10_000);
            });
        }
    }

    /// Two pixels, one grey value of 16 bits each, in both byte orders.
    #[test]
    fn plain_grey_of_16_bits_is_read_in_both_byte_orders() {
        for little in [true, false] {
            let s = |v: u16| if little { v.to_le_bytes() } else { v.to_be_bytes() };
            let l = |v: u32| if little { v.to_le_bytes() } else { v.to_be_bytes() };
            let mut d = if little { b"II".to_vec() } else { b"MM".to_vec() };
            d.extend(s(42));
            d.extend(l(12));
            d.extend([s(0xFFFF), s(0x8000)].concat());
            d.extend(s(6));
            for (tag, v) in [(256, 2), (257, 1), (258, 16), (259, 1), (262, 1), (273, 8)] {
                d.extend([s(tag), s(4)].concat());
                d.extend([l(1), l(v)].concat());
            }
            assert_eq!(super::rgba(&d, 10).unwrap(), (2, 1, vec![255, 255, 255, 255, 128, 128, 128, 255]));
        }
    }
}
