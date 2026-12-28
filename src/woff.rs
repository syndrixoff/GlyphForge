//! WOFF 1.0 and WOFF 2.0: packing a compiled font for the web and unpacking it again.

use crate::brotli;
use crate::model::FontProject;
use std::path::Path;

type Tables = Vec<([u8; 4], Vec<u8>)>;

/// Bytes read in order; every read past the end is an error.
struct In<'a>(&'a [u8], usize);

impl<'a> In<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let s = self.1.checked_add(n).and_then(|e| self.0.get(self.1..e)).ok_or("the web font ends too early")?;
        self.1 += n;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16, String> {
        self.take(2).map(|b| u16::from_be_bytes([b[0], b[1]]))
    }
    fn u32(&mut self) -> Result<usize, String> {
        self.take(4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize)
    }
    /// WOFF2 `255UInt16`.
    fn short(&mut self) -> Result<usize, String> {
        Ok(match self.u8()? {
            253 => self.u16()? as usize,
            254 => self.u8()? as usize + 506,
            255 => self.u8()? as usize + 253,
            v => v as usize,
        })
    }
    /// WOFF2 `UIntBase128`.
    fn base128(&mut self) -> Result<usize, String> {
        let mut v = 0usize;
        for i in 0..5 {
            let b = self.u8()?;
            if i == 0 && b == 0x80 {
                break;
            }
            v = v << 7 | (b & 0x7F) as usize;
            if b & 0x80 == 0 {
                return Ok(v);
            }
        }
        Err("a length in the web font is damaged".into())
    }
}

fn push16(out: &mut Vec<u8>, v: usize) {
    out.extend_from_slice(&(v as u16).to_be_bytes());
}

fn push32(out: &mut Vec<u8>, v: usize) {
    out.extend_from_slice(&(v as u32).to_be_bytes());
}

fn push_short(out: &mut Vec<u8>, v: usize) {
    match v {
        0..=252 => out.push(v as u8),
        253..=505 => out.extend_from_slice(&[255, (v - 253) as u8]),
        506..=761 => out.extend_from_slice(&[254, (v - 506) as u8]),
        _ => {
            out.push(253);
            push16(out, v);
        }
    }
}

fn push_base128(out: &mut Vec<u8>, v: usize) {
    for shift in [28, 21, 14, 7] {
        if v >> shift > 0 {
            out.push((v >> shift) as u8 & 0x7F | 0x80);
        }
    }
    out.push(v as u8 & 0x7F);
}

/// The flavour and tables of a compiled font.
fn split_sfnt(font: &[u8]) -> Result<([u8; 4], Tables), String> {
    let mut r = In(font, 0);
    let flavor = r.take(4)?.try_into().map_err(|_| "not a font")?;
    let n = r.u16()?;
    r.take(6)?;
    let mut tables = Vec::new();
    for _ in 0..n {
        let tag = r.take(4)?.try_into().map_err(|_| "not a font")?;
        r.u32()?;
        let (at, len) = (r.u32()?, r.u32()?);
        tables.push((tag, In(font, at).take(len)?.to_vec()));
    }
    Ok((flavor, tables))
}

fn checksum(data: &[u8]) -> u32 {
    data.chunks(4).fold(0u32, |sum, c| {
        let mut w = [0; 4];
        w[..c.len()].copy_from_slice(c);
        sum.wrapping_add(u32::from_be_bytes(w))
    })
}

/// Put tables back together as a plain font with fresh checksums.
fn join_sfnt(flavor: [u8; 4], mut tables: Tables) -> Vec<u8> {
    tables.sort_by(|a, b| a.0.cmp(&b.0));
    let n = tables.len();
    let power = n.max(1).ilog2() as usize;
    let mut out = flavor.to_vec();
    [n, 16 << power, power, (n * 16).saturating_sub(16 << power)].iter().for_each(|v| push16(&mut out, *v));
    let mut at = 12 + n * 16;
    let mut body = Vec::new();
    let mut head = None;
    for (tag, data) in &mut tables {
        if tag == b"head" && data.len() >= 12 {
            data[8..12].fill(0);
            head = Some(at + 8);
        }
        out.extend_from_slice(tag);
        push32(&mut out, checksum(data) as usize);
        push32(&mut out, at);
        push32(&mut out, data.len());
        body.extend_from_slice(data);
        body.resize(body.len().div_ceil(4) * 4, 0);
        at = 12 + n * 16 + body.len();
    }
    out.extend_from_slice(&body);
    if let Some(h) = head {
        let fix = 0xB1B0_AFBAu32.wrapping_sub(checksum(&out));
        out[h..h + 4].copy_from_slice(&fix.to_be_bytes());
    }
    out
}

/// Unpack a WOFF or WOFF2 file to the font inside.
pub fn decode(data: &[u8]) -> Result<Vec<u8>, String> {
    match data.get(..4) {
        Some(b"wOFF") => decode_woff1(data),
        Some(b"wOF2") => decode_woff2(data),
        _ => Err("This is not a WOFF or WOFF2 file".into()),
    }
}

// =============================================================================
// WOFF 1.0
// =============================================================================

/// Pack a compiled font as WOFF 1.0, each table compressed when that makes it smaller.
pub fn encode_woff1(font: &[u8]) -> Result<Vec<u8>, String> {
    let (flavor, tables) = split_sfnt(font)?;
    let mut out = b"wOFF".to_vec();
    out.extend_from_slice(&flavor);
    push32(&mut out, 0);
    push16(&mut out, tables.len());
    push16(&mut out, 0);
    push32(&mut out, 12 + tables.iter().map(|t| 16 + t.1.len().div_ceil(4) * 4).sum::<usize>());
    out.extend_from_slice(&[0, 1, 0, 0]);
    out.resize(44, 0);
    let mut body = Vec::new();
    let start = 44 + tables.len() * 20;
    for (tag, data) in &tables {
        let packed = brotli::zlib(data);
        let best = if packed.len() < data.len() { &packed } else { data };
        out.extend_from_slice(tag);
        push32(&mut out, start + body.len());
        push32(&mut out, best.len());
        push32(&mut out, data.len());
        // The checksum in the directory of the original font: `head` counts without its own.
        let mut plain = data.clone();
        if tag == b"head" && plain.len() >= 12 {
            plain[8..12].fill(0);
        }
        push32(&mut out, checksum(&plain) as usize);
        body.extend_from_slice(best);
        body.resize(body.len().div_ceil(4) * 4, 0);
    }
    out.extend_from_slice(&body);
    let total = (out.len() as u32).to_be_bytes();
    out[8..12].copy_from_slice(&total);
    Ok(out)
}

fn decode_woff1(data: &[u8]) -> Result<Vec<u8>, String> {
    let mut r = In(data, 4);
    let flavor = r.take(4)?.try_into().map_err(|_| "not a font")?;
    r.u32()?;
    let n = r.u16()?;
    r = In(data, 44);
    let mut tables = Vec::new();
    let mut all = 0;
    for _ in 0..n {
        let tag: [u8; 4] = r.take(4)?.try_into().map_err(|_| "not a font")?;
        let (at, packed, len) = (r.u32()?, r.u32()?, r.u32()?);
        r.u32()?;
        let raw = In(data, at).take(packed)?;
        // Tables that lie on top of each other could unpack to any size.
        all += packed;
        if all > data.len() {
            return Err("the table list of the WOFF file is damaged".into());
        }
        let table = if packed < len { raw.get(2..).and_then(|d| crate::trace::inflate(d, len)).ok_or("a table in the WOFF file is damaged")? } else { raw.to_vec() };
        if table.len() != len {
            return Err("a table in the WOFF file has the wrong size".into());
        }
        tables.push((tag, table));
    }
    Ok(join_sfnt(flavor, tables))
}

// =============================================================================
// WOFF 2.0
// =============================================================================

/// The 63 table tags WOFF 2.0 writes as a number.
const KNOWN_TAGS: [&[u8; 4]; 63] = [
    b"cmap", b"head", b"hhea", b"hmtx", b"maxp", b"name", b"OS/2", b"post", b"cvt ", b"fpgm",
    b"glyf", b"loca", b"prep", b"CFF ", b"VORG", b"EBDT", b"EBLC", b"gasp", b"hdmx", b"kern",
    b"LTSH", b"PCLT", b"VDMX", b"vhea", b"vmtx", b"BASE", b"GDEF", b"GPOS", b"GSUB", b"EBSC",
    b"JSTF", b"MATH", b"CBDT", b"CBLC", b"COLR", b"CPAL", b"SVG ", b"sbix", b"acnt", b"avar",
    b"bdat", b"bloc", b"bsln", b"cvar", b"fdsc", b"feat", b"fmtx", b"fvar", b"gvar", b"hsty",
    b"just", b"lcar", b"mort", b"morx", b"opbd", b"prop", b"trak", b"Zapf", b"Silf", b"Glat",
    b"Gloc", b"Feat", b"Sill",
];

/// The parts of a transformed `glyf` table, in file order.
#[derive(Default)]
struct Streams {
    contours: Vec<u8>,
    points: Vec<u8>,
    flags: Vec<u8>,
    glyphs: Vec<u8>,
    composites: Vec<u8>,
    boxes: Vec<u8>,
    instructions: Vec<u8>,
}

fn signed(v: usize) -> i32 {
    v as u16 as i16 as i32
}

/// Read a composite glyph's records; `true` when instructions follow them.
fn skip_components(r: &mut In) -> Result<bool, String> {
    let mut hinted = false;
    loop {
        let flags = r.u16()?;
        r.take(2 + if flags & 1 != 0 { 4 } else { 2 } + if flags & 8 != 0 { 2 } else if flags & 0x40 != 0 { 4 } else if flags & 0x80 != 0 { 8 } else { 0 })?;
        hinted |= flags & 0x100 != 0;
        if flags & 0x20 == 0 {
            return Ok(hinted);
        }
    }
}

/// `glyf` and `loca` in the form WOFF 2.0 compresses best, with the ends of its streams.
fn transform_glyf(glyf: &[u8], loca: &[u8], long: bool) -> Result<(Vec<u8>, Vec<usize>), String> {
    let n = (loca.len() / if long { 4 } else { 2 }).saturating_sub(1);
    let mut r = In(loca, 0);
    let ends: Vec<usize> = (0..=n).map(|_| if long { r.u32() } else { r.u16().map(|v| v as usize * 2) }).collect::<Result<_, _>>()?;
    let mut s = Streams::default();
    let mut bitmap = vec![0u8; n.div_ceil(32) * 4];
    let mut overlap = vec![0u8; n.div_ceil(8)];
    for g in 0..n {
        let data = glyf.get(ends[g]..ends[g + 1]).ok_or("damaged glyph index")?;
        if data.is_empty() {
            push16(&mut s.contours, 0);
            continue;
        }
        let mut r = In(data, 0);
        let count = r.u16()? as i16;
        let bbox = r.take(8)?;
        let mut keep_box = true;
        if count < 0 {
            s.contours.extend_from_slice(&[255, 255]);
            let hinted = skip_components(&mut r)?;
            s.composites.extend_from_slice(&data[10..r.1]);
            if hinted {
                let len = r.u16()? as usize;
                push_short(&mut s.glyphs, len);
                s.instructions.extend_from_slice(r.take(len)?);
            }
        } else if count == 0 {
            push16(&mut s.contours, 0);
            continue;
        } else {
            push16(&mut s.contours, count as usize);
            let mut points = 0;
            for _ in 0..count {
                let end = r.u16()? as usize + 1;
                push_short(&mut s.points, end.checked_sub(points).ok_or("damaged contour")?);
                points = end;
            }
            let len = r.u16()? as usize;
            let code = r.take(len)?;
            let mut flags = Vec::with_capacity(points);
            while flags.len() < points {
                let f = r.u8()?;
                let times = if f & 8 != 0 { r.u8()? as usize + 1 } else { 1 };
                flags.extend(std::iter::repeat(f).take(times));
            }
            flags.truncate(points);
            let mut axis = |short: u8, same: u8| -> Result<Vec<i32>, String> {
                flags.iter().map(|f| Ok(match (f & short != 0, f & same != 0) {
                    (true, true) => r.u8()? as i32,
                    (true, false) => -(r.u8()? as i32),
                    (false, true) => 0,
                    (false, false) => r.u16()? as i16 as i32,
                })).collect()
            };
            let (xs, ys) = (axis(2, 16)?, axis(4, 32)?);
            if flags[0] & 0x40 != 0 {
                overlap[g / 8] |= 0x80 >> (g % 8);
            }
            let (mut x, mut y) = (0, 0);
            let mut b = [i32::MAX, i32::MAX, i32::MIN, i32::MIN];
            for ((f, &dx), &dy) in flags.iter().zip(&xs).zip(&ys) {
                x += dx;
                y += dy;
                b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
                push_point(&mut s, f & 1 != 0, dx, dy);
            }
            keep_box = b.iter().flat_map(|v| (*v as i16).to_be_bytes()).ne(bbox.iter().copied());
            push_short(&mut s.glyphs, len);
            s.instructions.extend_from_slice(code);
        }
        if keep_box {
            bitmap[g / 8] |= 0x80 >> (g % 8);
            s.boxes.extend_from_slice(bbox);
        }
    }
    bitmap.extend_from_slice(&s.boxes);
    let any = overlap.iter().any(|b| *b > 0);
    let parts = [&s.contours, &s.points, &s.flags, &s.glyphs, &s.composites, &bitmap, &s.instructions];
    let mut out = vec![0, 0, 0, any as u8];
    push16(&mut out, n);
    push16(&mut out, long as usize);
    parts.iter().for_each(|p| push32(&mut out, p.len()));
    let mut cuts = Vec::new();
    for p in parts {
        out.extend_from_slice(p);
        cuts.push(out.len());
    }
    if any {
        out.extend_from_slice(&overlap);
    }
    Ok((out, cuts))
}

/// One point as a flag byte with one to four coordinate bytes.
fn push_point(s: &mut Streams, on: bool, dx: i32, dy: i32) {
    let (ax, ay) = (dx.unsigned_abs() as usize, dy.unsigned_abs() as usize);
    let (px, py) = ((dx >= 0) as usize, (dy >= 0) as usize);
    let signs = px + 2 * py;
    let out = &mut s.glyphs;
    let flag = if ax == 0 && ay < 1280 {
        out.push(ay as u8);
        ((ay & 0xF00) >> 7) + py
    } else if ay == 0 && ax < 1280 {
        out.push(ax as u8);
        10 + ((ax & 0xF00) >> 7) + px
    } else if ax < 65 && ay < 65 {
        out.push((((ax - 1) & 15) << 4 | ((ay - 1) & 15)) as u8);
        20 + ((ax - 1) & 0x30) + (((ay - 1) & 0x30) >> 2) + signs
    } else if ax < 769 && ay < 769 {
        out.extend_from_slice(&[(ax - 1) as u8, (ay - 1) as u8]);
        84 + 12 * ((ax - 1) >> 8) + 4 * ((ay - 1) >> 8) + signs
    } else if ax < 4096 && ay < 4096 {
        out.extend_from_slice(&[(ax >> 4) as u8, ((ax & 15) << 4 | ay >> 8) as u8, ay as u8]);
        120 + signs
    } else {
        push16(out, ax);
        push16(out, ay);
        124 + signs
    };
    s.flags.push(flag as u8 | if on { 0 } else { 128 });
}

fn read_point(flag: u8, r: &mut In) -> Result<(i32, i32), String> {
    let f = (flag & 127) as usize;
    let sign = |v: usize, plus: bool| if plus { v as i32 } else { -(v as i32) };
    let (x, y) = match f {
        0..=9 => return Ok((0, sign((f >> 1) << 8 | r.u8()? as usize, f & 1 == 1))),
        10..=19 => return Ok((sign(((f - 10) >> 1) << 8 | r.u8()? as usize, f & 1 == 1), 0)),
        20..=83 => {
            let b = r.u8()? as usize;
            (((f - 20) & 0x30) + (b >> 4) + 1, (((f - 20) & 0x0C) << 2) + (b & 15) + 1)
        }
        84..=119 => (((f - 84) / 12) * 256 + r.u8()? as usize + 1, ((f - 84) % 12 / 4) * 256 + r.u8()? as usize + 1),
        120..=123 => {
            let b = r.take(3)?;
            ((b[0] as usize) << 4 | b[1] as usize >> 4, (b[1] as usize & 15) << 8 | b[2] as usize)
        }
        _ => (r.u16()? as usize, r.u16()? as usize),
    };
    // Every group starts at a multiple of four, so the low bits are the signs.
    Ok((sign(x, f & 1 == 1), sign(y, f & 2 == 2)))
}

/// Rebuild `glyf` and `loca`; also returns the left edge of every glyph for `hmtx`.
fn restore_glyf(data: &[u8]) -> Result<(Vec<u8>, Vec<u8>, bool, Vec<i32>), String> {
    let mut r = In(data, 2);
    let options = r.u16()?;
    let n = r.u16()? as usize;
    let long = r.u16()? != 0;
    let sizes: Vec<usize> = (0..7).map(|_| r.u32()).collect::<Result<_, _>>()?;
    let mut parts = Vec::new();
    for size in sizes {
        parts.push(In(r.take(size)?, 0));
    }
    let overlap = if options & 1 != 0 { r.take(n.div_ceil(8))? } else { &[] };
    let [contours, points, flags, glyphs, composites, boxes, code] = &mut parts[..] else { return Err("damaged glyphs".into()) };
    let bitmap = boxes.take(n.div_ceil(32) * 4)?;
    let (mut glyf, mut starts, mut lefts) = (Vec::new(), vec![0usize], Vec::new());
    for g in 0..n {
        let count = contours.u16()?;
        let own_box = bitmap[g / 8] & (0x80 >> (g % 8)) != 0;
        let start = glyf.len();
        if count == 0xFFFF {
            let from = composites.1;
            let hinted = skip_components(composites)?;
            push16(&mut glyf, 0xFFFF);
            if !own_box {
                return Err("a composite glyph has no bounds".into());
            }
            glyf.extend_from_slice(boxes.take(8)?);
            glyf.extend_from_slice(&composites.0[from..composites.1]);
            if hinted {
                let len = glyphs.short()?;
                push16(&mut glyf, len);
                glyf.extend_from_slice(code.take(len)?);
            }
        } else if count > 0 {
            let mut ends = Vec::new();
            let mut total = 0;
            for _ in 0..count {
                total += points.short()?;
                ends.push(total.checked_sub(1).ok_or("damaged contour")?);
            }
            let mut b = [i32::MAX, i32::MAX, i32::MIN, i32::MIN];
            let (mut x, mut y) = (0i32, 0i32);
            let (mut marks, mut xs, mut ys): (Vec<u8>, Vec<u8>, Vec<u8>) = (Vec::new(), Vec::new(), Vec::new());
            for f in flags.take(total)? {
                let (dx, dy) = read_point(*f, glyphs)?;
                x = x.wrapping_add(dx);
                y = y.wrapping_add(dy);
                b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
                let mut mark = (f & 128 == 0) as u8;
                for (d, short, same, out) in [(dx, 2, 16, &mut xs), (dy, 4, 32, &mut ys)] {
                    if d == 0 {
                        mark |= same;
                    } else if d.abs() < 256 {
                        mark |= short | if d > 0 { same } else { 0 };
                        out.push(d.unsigned_abs() as u8);
                    } else {
                        push16(out, d as usize);
                    }
                }
                marks.push(mark);
            }
            if overlap.get(g / 8).is_some_and(|o| o & (0x80 >> (g % 8)) != 0) {
                marks.iter_mut().take(1).for_each(|m| *m |= 0x40);
            }
            push16(&mut glyf, count as usize);
            if own_box {
                glyf.extend_from_slice(boxes.take(8)?);
            } else {
                b.iter().for_each(|v| push16(&mut glyf, *v as usize));
            }
            ends.iter().for_each(|e| push16(&mut glyf, *e));
            let len = glyphs.short()?;
            push16(&mut glyf, len);
            glyf.extend_from_slice(code.take(len)?);
            let mut i = 0;
            while i < marks.len() {
                let run = marks[i..].iter().take(256).take_while(|m| **m == marks[i]).count();
                if run > 2 {
                    glyf.extend_from_slice(&[marks[i] | 8, (run - 1) as u8]);
                    i += run;
                } else {
                    glyf.push(marks[i]);
                    i += 1;
                }
            }
            glyf.extend_from_slice(&xs);
            glyf.extend_from_slice(&ys);
        } else if own_box {
            return Err("an empty glyph has bounds".into());
        }
        lefts.push(glyf.get(start + 2..start + 4).map_or(0, |b| signed((b[0] as usize) << 8 | b[1] as usize)));
        glyf.resize(glyf.len().div_ceil(4) * 4, 0);
        starts.push(glyf.len());
    }
    let long = long || glyf.len() > 0x1FFFE;
    let mut loca = Vec::new();
    starts.iter().for_each(|s| if long { push32(&mut loca, *s) } else { push16(&mut loca, *s / 2) });
    Ok((glyf, loca, long, lefts))
}

/// Pack a compiled font as WOFF 2.0.
pub fn encode_woff2(font: &[u8]) -> Result<Vec<u8>, String> {
    let (flavor, mut tables) = split_sfnt(font)?;
    tables.retain(|t| &t.0 != b"DSIG"); // a signature does not survive repacking
    tables.sort_by(|a, b| a.0.cmp(&b.0));
    let find = |tables: &Tables, tag: &[u8; 4]| tables.iter().position(|t| &t.0 == tag);
    let mut glyf = None;
    if let (Some(g), Some(l), Some(h)) = (find(&tables, b"glyf"), find(&tables, b"loca"), find(&tables, b"head")) {
        let long = tables[h].1.get(51) == Some(&1);
        glyf = Some(transform_glyf(&tables[g].1, &tables[l].1, long)?);
        // `loca` stands right after `glyf`.
        let loca = tables.remove(l);
        tables.insert(find(&tables, b"glyf").map_or(0, |g| g + 1), loca);
    }
    let (mut directory, mut stream, mut cuts) = (Vec::new(), Vec::new(), Vec::new());
    let mut total = 12;
    for (tag, data) in &mut tables {
        if tag == b"head" && data.len() >= 18 {
            data[8..12].fill(0); // made again when unpacking
            data[16] |= 0x08; // "went through a lossless transform"
        }
        total += 16 + data.len().div_ceil(4) * 4;
        let known = KNOWN_TAGS.iter().position(|t| *t == tag);
        directory.push(known.unwrap_or(63) as u8);
        if known.is_none() {
            directory.extend_from_slice(tag);
        }
        push_base128(&mut directory, data.len());
        match &glyf {
            Some((packed, ends)) if tag == b"glyf" => {
                push_base128(&mut directory, packed.len());
                cuts.extend(ends.iter().map(|e| stream.len() + e));
                stream.extend_from_slice(packed);
            }
            Some(_) if tag == b"loca" => push_base128(&mut directory, 0),
            _ => stream.extend_from_slice(data),
        }
        cuts.push(stream.len());
    }
    let packed = brotli::compress(&stream, &cuts);
    let mut out = b"wOF2".to_vec();
    out.extend_from_slice(&flavor);
    push32(&mut out, 0);
    push16(&mut out, tables.len());
    push16(&mut out, 0);
    push32(&mut out, total);
    push32(&mut out, packed.len());
    out.extend_from_slice(&[0, 1, 0, 0]);
    out.resize(48, 0);
    out.extend_from_slice(&directory);
    out.extend_from_slice(&packed);
    out.resize(out.len().div_ceil(4) * 4, 0);
    let len = (out.len() as u32).to_be_bytes();
    out[8..12].copy_from_slice(&len);
    Ok(out)
}

fn decode_woff2(data: &[u8]) -> Result<Vec<u8>, String> {
    let mut r = In(data, 4);
    let flavor: [u8; 4] = r.take(4)?.try_into().map_err(|_| "not a font")?;
    if &flavor == b"ttcf" {
        return Err("This WOFF2 file is a collection of several fonts, which cannot be opened".into());
    }
    r.u32()?;
    let n = r.u16()?;
    r.u16()?;
    r.u32()?;
    let packed = r.u32()?;
    r = In(data, 48);
    let mut list = Vec::new();
    for _ in 0..n {
        let flags = r.u8()?;
        let tag: [u8; 4] = if flags & 63 == 63 { r.take(4)?.try_into().map_err(|_| "not a font")? } else { *KNOWN_TAGS[(flags & 63) as usize] };
        let len = r.base128()?;
        let version = flags >> 6;
        let outline = &tag == b"glyf" || &tag == b"loca";
        let changed = if outline { version == 0 } else { version != 0 };
        list.push((tag, if changed { r.base128()? } else { len }, changed));
    }
    let size = list.iter().try_fold(0usize, |s, t| s.checked_add(t.1)).filter(|s| *s < 1 << 30).ok_or("the WOFF2 file is too large")?;
    // Fonts pack to about a third, hardly ever to less than a hundredth.
    if size > (16 << 20) + data.len().saturating_mul(400) {
        return Err("the sizes in the WOFF2 file are damaged".into());
    }
    let stream = brotli::decompress(r.take(packed)?, size)?;
    let mut all = In(&stream, 0);
    let (mut tables, mut metrics): (Tables, Option<Vec<u8>>) = (Vec::new(), None);
    let mut outlines = None;
    for (tag, len, changed) in list {
        let raw = all.take(len)?;
        match (&tag, changed) {
            (b"glyf", true) => outlines = Some(restore_glyf(raw)?),
            (b"loca", true) => {}
            (b"hmtx", true) => metrics = Some(raw.to_vec()),
            (_, true) => return Err(format!("the table {} is packed in an unknown way", String::from_utf8_lossy(&tag))),
            _ => tables.push((tag, raw.to_vec())),
        }
    }
    if let Some((glyf, loca, long, lefts)) = outlines {
        if let Some(raw) = metrics {
            // Left bearings equal to the left edge of the outline were left out.
            let wide = tables.iter().find(|t| &t.0 == b"hhea").and_then(|t| In(&t.1, 34).u16().ok()).ok_or("the font has no metrics")? as usize;
            let mut r = In(&raw, 0);
            let flags = r.u8()?;
            let widths: Vec<u16> = (0..wide).map(|_| r.u16()).collect::<Result<_, _>>()?;
            let mut out = Vec::new();
            for (g, left) in lefts.iter().enumerate() {
                if let Some(w) = widths.get(g) {
                    push16(&mut out, *w as usize);
                }
                let omitted = flags & if g < wide { 1 } else { 2 } != 0;
                push16(&mut out, if omitted { *left as usize } else { r.u16()? as usize });
            }
            tables.push((*b"hmtx", out));
        }
        if let Some(h) = tables.iter_mut().find(|t| &t.0 == b"head").and_then(|t| t.1.get_mut(50..52)) {
            h.copy_from_slice(&[0, long as u8]);
        }
        tables.push((*b"glyf", glyf));
        tables.push((*b"loca", loca));
    } else if metrics.is_some() {
        return Err("the metrics of the WOFF2 file need outlines that are not there".into());
    }
    Ok(join_sfnt(flavor, tables))
}

/// Compile a master and write it as WOFF2; returns the size of the file.
pub fn export_woff2_file(project: &FontProject, master: &str, out_path: &Path) -> Result<usize, String> {
    let woff2 = encode_woff2(&crate::ttf_compiler::compile_static_ttf(project, master))?;
    crate::export::write_file(out_path, &woff2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_fonts_unpack_to_the_same_font() {
        let p = crate::opentype::seed_demo_project();
        let ttf = crate::ttf_compiler::compile_static_ttf_hinted(&p, "Regular");
        let plain = split_sfnt(&ttf).unwrap().1;
        let otf = crate::otf_cff::compile_static_otf(&p, "Regular");
        for font in [&ttf, &otf] {
            for packed in [encode_woff1(font).unwrap(), encode_woff2(font).unwrap()] {
                assert!(packed.len() < font.len());
                let (flavor, back) = split_sfnt(&decode(&packed).unwrap()).unwrap();
                assert_eq!(flavor, font[..4]);
                assert_eq!(back.len(), split_sfnt(font).unwrap().1.len());
                for cut in 0..packed.len() {
                    let _ = decode(&packed[..cut]); // never panics
                }
            }
        }
        let one = split_sfnt(&decode(&encode_woff1(&ttf).unwrap()).unwrap()).unwrap().1;
        assert_eq!(one, plain);
        let a = crate::importers::import_ttf_bytes(&ttf).unwrap();
        let b = crate::importers::import_ttf_bytes(&encode_woff2(&ttf).unwrap()).unwrap();
        assert_eq!(a.glyphs, b.glyphs);
    }

    #[test]
    fn long_runs_of_equal_points_survive() {
        use crate::model::{Contour, Node, NodeKind};
        for n in [255, 256, 257, 520] {
            // A staircase whose steps are all alike, closed far below.
            let mut nodes: Vec<Node> = (0..n).map(|i| Node::on(i as f32 * 3.0, i as f32 * 2.0 + (i % 2) as f32, NodeKind::Corner)).collect();
            nodes.push(Node::on(3000.0, -500.0, NodeKind::Corner));
            let mut p = crate::opentype::seed_demo_project();
            for l in p.glyphs.get_mut("A").unwrap().layers.values_mut() {
                l.elements = vec![crate::model::Element::outline("steps", vec![Contour::new(nodes.clone(), true)])];
            }
            let ttf = crate::ttf_compiler::compile_static_ttf(&p, "Regular");
            let back = crate::importers::import_ttf_bytes(&encode_woff2(&ttf).unwrap()).unwrap();
            let layer = back.glyphs["A"].layers.values().next().unwrap();
            assert_eq!(layer.all_contours()[0].nodes.len(), n + 1);
        }
    }

    #[test]
    fn every_point_form_reads_back() {
        for d in [0, 1, 16, 17, 64, 65, 255, 256, 768, 769, 1279, 1280, 4095, 4096, 30_000] {
            for e in [0, 1, 48, 64, 65, 512, 768, 769, 1279, 1280, 4095, 4096, 30_000] {
                for (dx, dy) in [(d, e), (-d, e), (d, -e), (-d, -e)] {
                    let mut s = Streams::default();
                    push_point(&mut s, true, dx, dy);
                    assert_eq!(read_point(s.flags[0], &mut In(&s.glyphs, 0)).unwrap(), (dx, dy));
                }
            }
        }
    }
}
