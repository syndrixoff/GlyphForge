//! Lossless compression for web fonts: a Brotli (RFC 7932) coder and decoder and a deflate
//! (RFC 1951) coder. Both coders share the search for repeats and the Huffman codes.

use std::collections::BinaryHeap;

const DICTIONARY: &[u8; 122_784] = include_bytes!("dictionary.bin");
/// Words of each length in the dictionary, as a power of two.
const DICT_BITS: [u8; 25] = [0, 0, 0, 0, 10, 10, 11, 11, 10, 10, 10, 10, 10, 9, 9, 8, 7, 7, 8, 7, 7, 6, 6, 5, 5];
// Text before the word, what happens to the word, text after it.
const AFFIXES: [&[u8]; 50] = [
    b" ", b", ", b" of the ", b" of ", b"s ", b".", b" and ", b" in ", b"\"", b" to ", b"\">", b"\n", b". ", b"]", b" for ", b" a ", b" that ", b"'", b" with ", b" from ", b" by ", b"(", b". The ", b" on ", b" as ", b" is ", b"ing ", b"\n\t", b":", b"ed ", b"=\"", b" at ", b"ly ", b",", b"='", b".com/", b". This ", b" not ", b"er ", b"al ", b"ful ", b"ive ", b"less ", b"est ", b"ize ", b"\xc2\xa0", b"ous ", b" the ", b"e ", b"",
];
const TRANSFORMS: [(u8, u8, u8); 121] = [
    (49, 0, 49), (49, 0, 0), (0, 0, 0), (49, 12, 49), (49, 10, 0), (49, 0, 47), (0, 0, 49), (4, 0, 0),
    (49, 0, 3), (49, 10, 49), (49, 0, 6), (49, 13, 49), (49, 1, 49), (1, 0, 0), (49, 0, 1), (0, 10, 0),
    (49, 0, 7), (49, 0, 9), (48, 0, 0), (49, 0, 8), (49, 0, 5), (49, 0, 10), (49, 0, 11), (49, 3, 49),
    (49, 0, 13), (49, 0, 14), (49, 14, 49), (49, 2, 49), (49, 0, 15), (49, 0, 16), (0, 10, 49), (49, 0, 12),
    (5, 0, 49), (0, 0, 1), (49, 15, 49), (49, 0, 18), (49, 0, 17), (49, 0, 19), (49, 0, 20), (49, 16, 49),
    (49, 17, 49), (47, 0, 49), (49, 4, 49), (49, 0, 22), (49, 11, 49), (49, 0, 23), (49, 0, 24), (49, 0, 25),
    (49, 7, 49), (49, 1, 26), (49, 0, 27), (49, 0, 28), (0, 0, 12), (49, 0, 29), (49, 20, 49), (49, 18, 49),
    (49, 6, 49), (49, 0, 21), (49, 10, 1), (49, 8, 49), (49, 0, 31), (49, 0, 32), (47, 0, 3), (49, 5, 49),
    (49, 9, 49), (0, 10, 1), (49, 10, 8), (5, 0, 21), (49, 11, 0), (49, 10, 10), (49, 0, 30), (0, 0, 5),
    (35, 0, 49), (47, 0, 2), (49, 10, 17), (49, 0, 36), (49, 0, 33), (5, 0, 0), (49, 10, 21), (49, 10, 5),
    (49, 0, 37), (0, 0, 30), (49, 0, 38), (0, 11, 0), (49, 0, 39), (0, 11, 49), (49, 0, 34), (49, 11, 8),
    (49, 10, 12), (0, 0, 21), (49, 0, 40), (0, 10, 12), (49, 0, 41), (49, 0, 42), (49, 11, 17), (49, 0, 43),
    (0, 10, 5), (49, 11, 10), (0, 0, 34), (49, 10, 33), (49, 0, 44), (49, 11, 5), (45, 0, 49), (0, 0, 33),
    (49, 10, 30), (49, 11, 30), (49, 0, 46), (49, 11, 1), (49, 10, 34), (0, 10, 33), (0, 11, 30), (0, 11, 1),
    (49, 11, 33), (49, 11, 21), (49, 11, 12), (0, 11, 5), (49, 11, 34), (0, 11, 12), (0, 10, 30), (0, 11, 34),
    (0, 10, 34),
];

const INSERT: [(u32, u32); 24] = [(0, 0), (1, 0), (2, 0), (3, 0), (4, 0), (5, 0), (6, 1), (8, 1), (10, 2), (14, 2), (18, 3), (26, 3), (34, 4), (50, 4), (66, 5), (98, 5), (130, 6), (194, 7), (322, 8), (578, 9), (1090, 10), (2114, 12), (6210, 14), (22594, 24)];
const COPY: [(u32, u32); 24] = [(2, 0), (3, 0), (4, 0), (5, 0), (6, 0), (7, 0), (8, 0), (9, 0), (10, 1), (12, 1), (14, 2), (18, 2), (22, 3), (30, 3), (38, 4), (54, 4), (70, 5), (102, 5), (134, 6), (198, 7), (326, 8), (582, 9), (1094, 10), (2118, 24)];
/// The nine 64-symbol cells of the command alphabet after the first two: (insert row, copy row).
const CELLS: [(usize, usize); 9] = [(0, 0), (0, 1), (1, 0), (1, 1), (0, 2), (2, 0), (1, 2), (2, 1), (2, 2)];
const LENGTH_ORDER: [usize; 18] = [1, 2, 3, 4, 0, 5, 17, 6, 16, 7, 8, 9, 10, 11, 12, 13, 14, 15];

// =============================================================================
// Shared: bits, Huffman codes, repeats
// =============================================================================

/// Bits packed from the least significant end.
#[derive(Default)]
struct Writer {
    out: Vec<u8>,
    acc: u64,
    n: u32,
}

impl Writer {
    fn put(&mut self, value: u32, count: u32) {
        self.acc |= (value as u64) << self.n;
        self.n += count;
        while self.n >= 8 {
            self.out.push(self.acc as u8);
            self.acc >>= 8;
            self.n -= 8;
        }
    }

    fn finish(mut self) -> Vec<u8> {
        if self.n > 0 {
            self.out.push(self.acc as u8);
        }
        self.out
    }
}

/// Lengths of a Huffman code for `counts`, none above `limit`.
fn code_lengths(counts: &[u32], limit: u32) -> Vec<u8> {
    let mut lens = vec![0u8; counts.len()];
    let used: Vec<usize> = (0..counts.len()).filter(|&i| counts[i] > 0).collect();
    if used.len() < 2 {
        used.iter().for_each(|&i| lens[i] = 1);
        return lens;
    }
    let mut floor = 1;
    loop {
        // Raising the smallest counts makes the tree flatter until it fits the limit.
        let mut parent = vec![0usize; used.len() * 2 - 1];
        let mut heap: BinaryHeap<std::cmp::Reverse<(u64, usize)>> = used.iter().enumerate().map(|(k, &i)| std::cmp::Reverse((counts[i].max(floor) as u64, k))).collect();
        let mut next = used.len();
        while let (Some(a), Some(b)) = (heap.pop(), heap.pop()) {
            parent[a.0 .1] = next;
            parent[b.0 .1] = next;
            if next + 1 < parent.len() {
                heap.push(std::cmp::Reverse((a.0 .0 + b.0 .0, next)));
            }
            next += 1;
        }
        let mut depth = vec![0u32; parent.len()];
        for k in (0..parent.len() - 1).rev() {
            depth[k] = depth[parent[k]] + 1;
        }
        if depth.iter().all(|d| *d <= limit) {
            used.iter().enumerate().for_each(|(k, &i)| lens[i] = depth[k] as u8);
            return lens;
        }
        floor *= 2;
    }
}

/// Canonical codes with their bits reversed, ready for `Writer::put`.
fn codes(lens: &[u8]) -> Vec<u32> {
    let mut next = [0u32; 17];
    for len in 1..16 {
        next[len + 1] = (next[len] + lens.iter().filter(|l| **l as usize == len).count() as u32) << 1;
    }
    lens.iter()
        .map(|&l| {
            if l == 0 {
                return 0;
            }
            let c = next[l as usize];
            next[l as usize] += 1;
            c.reverse_bits() >> (32 - l as u32)
        })
        .collect()
}

/// `literals` bytes as they are, then `len` bytes copied from `distance` back (0 at the end).
struct Step {
    literals: usize,
    len: usize,
    distance: usize,
}

/// Find repeats in `data[from..to]`; copies may reach back before `from`.
struct Matcher<'a> {
    data: &'a [u8],
    head: Vec<u32>,
    prev: Vec<u32>,
    window: usize,
    max_len: usize,
    done: usize,
}

impl<'a> Matcher<'a> {
    fn new(data: &'a [u8], window: usize, max_len: usize) -> Self {
        Self { data, head: vec![u32::MAX; 1 << 18], prev: vec![u32::MAX; data.len()], window, max_len, done: 0 }
    }

    #[inline]
    fn slot(&self, i: usize) -> Option<usize> {
        let b = self.data.get(i..i + 4)?;
        Some((u32::from_le_bytes([b[0], b[1], b[2], b[3]]).wrapping_mul(0x1E35_A7BD) >> 14) as usize)
    }

    /// Make every position before `i` findable.
    fn index_to(&mut self, i: usize) {
        while self.done < i {
            if let Some(h) = self.slot(self.done) {
                self.prev[self.done] = self.head[h];
                self.head[h] = self.done as u32;
            }
            self.done += 1;
        }
    }

    /// Fast 8-byte-at-a-time common prefix length between `data[a..]` and `data[b..]`.
    #[inline]
    fn match_len(&self, a: usize, b: usize, limit: usize) -> usize {
        let sa = &self.data[a..a + limit];
        let sb = &self.data[b..b + limit];
        let mut k = 0;
        while k + 8 <= limit {
            let va = u64::from_le_bytes(sa[k..k + 8].try_into().unwrap());
            let vb = u64::from_le_bytes(sb[k..k + 8].try_into().unwrap());
            let diff = va ^ vb;
            if diff != 0 {
                return k + (diff.trailing_zeros() as usize >> 3);
            }
            k += 8;
        }
        while k < limit && sa[k] == sb[k] {
            k += 1;
        }
        k
    }

    /// The best copy for position `i`: (gain, length, distance).
    fn best(&mut self, i: usize, to: usize, recent: usize) -> (i64, usize, usize) {
        self.index_to(i);
        let room = (to - i).min(self.max_len);
        let mut best = (0, 0, 0);
        if recent > 0 && recent <= i {
            let len = self.match_len(i - recent, i, room);
            if len >= 3 {
                best = (len as i64 * 12 - 6, len, recent);
            }
        }
        if room < 4 {
            return best;
        }
        let cur4 = u32::from_ne_bytes(self.data[i..i + 4].try_into().unwrap());
        let mut at = self.slot(i).map_or(u32::MAX, |h| self.head[h]);
        for _ in 0..96 {
            if at == u32::MAX || i - at as usize > self.window {
                break;
            }
            let from = at as usize;
            if best.1 < room
                && self.data[from + best.1] == self.data[i + best.1]
                && u32::from_ne_bytes(self.data[from..from + 4].try_into().unwrap()) == cur4
            {
                let len = 4 + self.match_len(from + 4, i + 4, room - 4);
                let gain = len as i64 * 12 - 24 - 2 * (i - from).ilog2() as i64;
                if gain > best.0 {
                    best = (gain, len, i - from);
                }
            }
            if best.1 >= room.min(512) {
                break;
            }
            at = self.prev[from];
        }
        best
    }

    fn steps(&mut self, from: usize, to: usize) -> Vec<Step> {
        let mut out = Vec::new();
        let (mut i, mut start, mut recent) = (from, from, 0);
        let mut now = self.best(i, to, recent);
        while i < to {
            if now.1 == 0 {
                i += 1;
                if i < to {
                    now = self.best(i, to, recent);
                }
                continue;
            }
            // A clearly better copy one byte later is worth one more literal.
            if i + 1 < to && now.1 < 128 {
                let later = self.best(i + 1, to, recent);
                if later.0 > now.0 + 10 {
                    i += 1;
                    now = later;
                    continue;
                }
            }
            out.push(Step { literals: i - start, len: now.1, distance: now.2 });
            recent = now.2;
            i += now.1;
            start = i;
            if i < to {
                now = self.best(i, to, recent);
            }
        }
        if start < to {
            out.push(Step { literals: to - start, len: 0, distance: 0 });
        }
        out
    }
}

// =============================================================================
// Deflate
// =============================================================================

/// Compress to a zlib stream (RFC 1950), as WOFF 1.0 stores its tables.
pub fn zlib(data: &[u8]) -> Vec<u8> {
    const LEN: [u32; 29] = [3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258];
    const DIST: [u32; 30] = [1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577];
    const ORDER: [usize; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];
    let len_code = |n: usize| LEN.iter().rposition(|b| *b as usize <= n).unwrap_or(0);
    let len_bits = |c: usize| if c < 8 || c == 28 { 0 } else { c as u32 / 4 - 1 };
    let dist_code = |n: usize| DIST.iter().rposition(|b| *b as usize <= n).unwrap_or(0);
    let dist_bits = |c: usize| if c < 4 { 0 } else { c as u32 / 2 - 1 };

    let mut w = Writer::default();
    w.put(0x78, 8);
    w.put(0xDA, 8);
    let mut finder = Matcher::new(data, 32_768, 258);
    let mut from = 0;
    loop {
        let to = (from + (1 << 17)).min(data.len());
        let steps = finder.steps(from, to);
        let (mut lit, mut dist) = (vec![0u32; 286], vec![0u32; 30]);
        lit[256] = 1;
        let mut at = from;
        for s in &steps {
            data[at..at + s.literals].iter().for_each(|b| lit[*b as usize] += 1);
            at += s.literals + s.len;
            if s.len > 0 {
                lit[257 + len_code(s.len)] += 1;
                dist[dist_code(s.distance)] += 1;
            }
        }
        // At least two codes of each kind, so every decoder accepts the tables.
        for k in 0..2 {
            lit[k] = lit[k].max(1);
            dist[k] = dist[k].max(1);
        }
        let (ll, dl) = (code_lengths(&lit, 15), code_lengths(&dist, 15));
        let (lc, dc) = (codes(&ll), codes(&dl));
        let all: Vec<u8> = ll.iter().chain(&dl).copied().collect();
        let mut packed: Vec<(usize, u32, u32)> = Vec::new();
        let mut i = 0;
        while i < all.len() {
            let run = all[i..].iter().take_while(|l| **l == all[i]).count();
            if all[i] == 0 && run >= 3 {
                let n = run.min(138);
                packed.push(if n < 11 { (17, n as u32 - 3, 3) } else { (18, n as u32 - 11, 7) });
                i += n;
            } else {
                packed.push((all[i] as usize, 0, 0));
                i += 1;
                let mut rest = if all[i - 1] == 0 { 0 } else { run - 1 };
                while rest >= 3 {
                    let n = rest.min(6);
                    packed.push((16, n as u32 - 3, 2));
                    i += n;
                    rest -= n;
                }
            }
        }
        let mut cc = vec![0u32; 19];
        packed.iter().for_each(|p| cc[p.0] += 1);
        let cl = code_lengths(&cc, 7);
        let ck = codes(&cl);
        w.put((to == data.len()) as u32, 1);
        w.put(2, 2);
        w.put(286 - 257, 5);
        w.put(30 - 1, 5);
        w.put(19 - 4, 4);
        ORDER.iter().for_each(|&k| w.put(cl[k] as u32, 3));
        for (sym, extra, bits) in packed {
            w.put(ck[sym], cl[sym] as u32);
            w.put(extra, bits);
        }
        at = from;
        for s in &steps {
            for b in &data[at..at + s.literals] {
                w.put(lc[*b as usize], ll[*b as usize] as u32);
            }
            at += s.literals + s.len;
            if s.len > 0 {
                let c = len_code(s.len);
                w.put(lc[257 + c], ll[257 + c] as u32);
                w.put(s.len as u32 - LEN[c], len_bits(c));
                let d = dist_code(s.distance);
                w.put(dc[d], dl[d] as u32);
                w.put(s.distance as u32 - DIST[d], dist_bits(d));
            }
        }
        w.put(lc[256], ll[256] as u32);
        from = to;
        if from == data.len() {
            break;
        }
    }
    let mut out = w.finish();
    let (mut a, mut b) = (1u32, 0u32);
    for x in data {
        a = (a + *x as u32) % 65_521;
        b = (b + a) % 65_521;
    }
    out.extend_from_slice(&((b << 16) | a).to_be_bytes());
    out
}

// =============================================================================
// Brotli coder
// =============================================================================

/// Write one prefix code and return its (codes, lengths).
fn put_code(w: &mut Writer, counts: &[u32], alphabet_bits: u32) -> (Vec<u32>, Vec<u8>) {
    let used: Vec<usize> = (0..counts.len()).filter(|&i| counts[i] > 0).collect();
    if used.len() <= 2 {
        w.put(1, 2);
        w.put((used.len().max(1) - 1) as u32, 2);
        w.put(used.first().copied().unwrap_or(0) as u32, alphabet_bits);
        let mut lens = vec![0u8; counts.len()];
        if let [a, b] = used[..] {
            w.put(b as u32, alphabet_bits);
            lens[a] = 1;
            lens[b] = 1;
        }
        return (codes(&lens), lens);
    }
    let lens = code_lengths(counts, 15);
    let end = lens.iter().rposition(|l| *l > 0).map_or(0, |i| i + 1);
    // Runs are written as digits, each at least one, of base 4 (repeat) or 8 (zeros).
    let mut packed: Vec<(usize, u32, u32)> = Vec::new();
    let (mut i, mut previous) = (0, 8u8);
    while i < end {
        let run = lens[i..end].iter().take_while(|l| **l == lens[i]).count();
        let (sym, bits) = if lens[i] == 0 { (17, 3u32) } else { (16, 2) };
        let mut n = run;
        if lens[i] != 0 && lens[i] != previous {
            packed.push((lens[i] as usize, 0, 0));
            previous = lens[i];
            n -= 1;
        }
        if n < 3 {
            packed.extend(std::iter::repeat((lens[i] as usize, 0, 0)).take(n));
        } else {
            let mut digits = Vec::new();
            n -= 3;
            loop {
                digits.push((sym, n as u32 & ((1 << bits) - 1), bits));
                n >>= bits;
                if n == 0 {
                    break;
                }
                n -= 1;
            }
            packed.extend(digits.into_iter().rev());
        }
        i += run;
    }
    let mut counts = vec![0u32; 18];
    packed.iter().for_each(|p| counts[p.0] += 1);
    let mut cl = code_lengths(&counts, 5);
    let ck = codes(&cl);
    w.put(0, 2);
    let mut space = 32i32;
    for k in LENGTH_ORDER {
        let (v, n) = [(0, 2), (7, 4), (3, 3), (2, 2), (1, 2), (15, 4)][cl[k] as usize];
        w.put(v, n);
        if cl[k] > 0 {
            space -= 32 >> cl[k];
        }
        if space <= 0 {
            break;
        }
    }
    if space > 0 {
        cl.fill(0); // a single length takes no bits
    }
    for (sym, extra, bits) in packed {
        w.put(ck[sym] * (cl[sym] > 0) as u32, cl[sym] as u32);
        w.put(extra, bits);
    }
    (codes(&lens), lens)
}

/// The short codes for distances near the last four; `None` when the distance is not positive.
fn recent_distance(ring: &[usize; 4], code: usize) -> Option<usize> {
    let (index, delta): (usize, i64) = match code {
        0..=3 => (code, 0),
        4..=9 => (0, [-1, 1, -2, 2, -3, 3][code - 4]),
        _ => (1, [-1, 1, -2, 2, -3, 3][code - 10]),
    };
    let d = ring[index] as i64 + delta;
    (d > 0).then_some(d as usize)
}

/// Compress to a Brotli stream. `parts` are the ends of stretches of similar data; each gets
/// its own codes.
pub fn compress(data: &[u8], parts: &[usize]) -> Vec<u8> {
    const WINDOW_BITS: u32 = 22;
    let mut w = Writer::default();
    w.put(1 | ((WINDOW_BITS - 17) << 1), 4);
    let mut finder = Matcher::new(data, (1 << WINDOW_BITS) - 16, 1 << 20);
    let mut ends: Vec<usize> = Vec::new();
    for &e in parts.iter().chain(std::iter::once(&data.len())) {
        let mut last = ends.last().copied().unwrap_or(0);
        while e > last && e - last > 1 << 22 {
            last += 1 << 22;
            ends.push(last);
        }
        if e >= last + 512 {
            ends.push(e);
        }
    }
    match ends.last_mut() {
        Some(e) => *e = data.len(),
        None if !data.is_empty() => ends.push(data.len()),
        None => {}
    }
    let mut ring = [4usize, 11, 15, 16];
    let mut from = 0;
    for to in ends {
        let steps = finder.steps(from, to);
        // (command symbol, insert extra, copy extra, distance symbol and extra)
        let mut plan = Vec::with_capacity(steps.len());
        for s in &steps {
            let ic = INSERT.iter().rposition(|t| t.0 as usize <= s.literals).unwrap_or(0);
            let cc = COPY.iter().rposition(|t| t.0 as usize <= s.len).unwrap_or(0);
            let mut distance = None;
            if s.len > 0 {
                let code = (0..16).find(|&c| recent_distance(&ring, c) == Some(s.distance));
                if code != Some(0) {
                    ring = [s.distance, ring[0], ring[1], ring[2]];
                }
                distance = Some(match code {
                    Some(c) => (c, 0, 0),
                    None => {
                        let d = s.distance as u32 + 3;
                        let bits = d.ilog2() - 1;
                        let high = (d >> bits) & 1;
                        (16 + 2 * (bits as usize - 1) + high as usize, d - ((2 + high) << bits), bits)
                    }
                });
            }
            let same = distance.map_or(true, |d| d.0 == 0) && ic < 8 && cc < 16;
            let cell = if same { cc / 8 } else { 2 + CELLS.iter().position(|c| *c == (ic / 8, cc / 8)).unwrap_or(0) };
            plan.push((cell * 64 + (ic % 8) * 8 + cc % 8, ic, cc, distance.filter(|_| !same)));
        }
        let (mut lit, mut cmd, mut dist) = (vec![0u32; 256], vec![0u32; 704], vec![0u32; 64]);
        let mut at = from;
        for (s, p) in steps.iter().zip(&plan) {
            data[at..at + s.literals].iter().for_each(|b| lit[*b as usize] += 1);
            at += s.literals + s.len;
            cmd[p.0] += 1;
            if let Some(d) = p.3 {
                dist[d.0] += 1;
            }
        }
        let size = (to - from - 1) as u32;
        let nibbles = if size < 1 << 16 { 4 } else if size < 1 << 20 { 5 } else { 6 };
        w.put(0, 1); // not the last
        w.put(nibbles - 4, 2);
        w.put(size, nibbles * 4);
        w.put(0, 1); // compressed
        w.put(0, 3); // one block type for literals, commands and distances
        w.put(0, 6); // no postfix bits, no direct distances
        w.put(0, 2); // literal context mode, unused with one tree
        w.put(0, 2); // one literal tree, one distance tree
        let (lc, ll) = put_code(&mut w, &lit, 8);
        let (cc, cl) = put_code(&mut w, &cmd, 10);
        let (dc, dl) = put_code(&mut w, &dist, 6);
        at = from;
        for (s, (sym, ic, copy, distance)) in steps.iter().zip(plan) {
            w.put(cc[sym], cl[sym] as u32);
            w.put(s.literals as u32 - INSERT[ic].0, INSERT[ic].1);
            w.put((s.len as u32).max(2) - COPY[copy].0, COPY[copy].1);
            for b in &data[at..at + s.literals] {
                w.put(lc[*b as usize], ll[*b as usize] as u32);
            }
            at += s.literals + s.len;
            if let Some((d, extra, bits)) = distance {
                w.put(dc[d], dl[d] as u32);
                w.put(extra, bits);
            }
        }
        from = to;
    }
    w.put(3, 2); // last and empty
    w.finish()
}

// =============================================================================
// Brotli decoder
// =============================================================================

struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

type Bad = &'static str;
const SHORT: Bad = "the Brotli data ends too early";
const BROKEN: Bad = "the Brotli data is damaged";

impl Reader<'_> {
    fn bits(&mut self, n: u32) -> Result<usize, Bad> {
        let mut v = 0;
        for i in 0..n as usize {
            let byte = *self.data.get(self.at >> 3).ok_or(SHORT)?;
            v |= ((byte >> (self.at & 7)) as usize & 1) << i;
            self.at += 1;
        }
        Ok(v)
    }

    /// 1 to 256, in the format's variable form.
    fn count(&mut self) -> Result<usize, Bad> {
        if self.bits(1)? == 0 {
            return Ok(1);
        }
        let n = self.bits(3)? as u32;
        Ok(1 + (1 << n) + self.bits(n)?)
    }
}

/// A canonical code: a lookup of the first 9 bits, then symbols by length.
struct Code {
    fast: Vec<(u16, u8)>,
    counts: [u32; 16],
    symbols: Vec<u16>,
    single: Option<u16>,
}

impl Code {
    fn new(lens: &[u8]) -> Self {
        let mut symbols: Vec<u16> = (0..lens.len()).filter(|&i| lens[i] > 0).map(|i| i as u16).collect();
        symbols.sort_by_key(|&s| (lens[s as usize], s));
        let mut counts = [0; 16];
        symbols.iter().for_each(|&s| counts[lens[s as usize] as usize] += 1);
        let mut fast = vec![(0, 0); 512];
        for (s, c) in codes(lens).into_iter().enumerate().filter(|(s, _)| (1..=9).contains(&lens[*s])) {
            let step = 1usize << lens[s];
            fast.iter_mut().skip(c as usize).step_by(step).for_each(|f| *f = (s as u16, lens[s]));
        }
        let single = (symbols.len() == 1).then(|| symbols[0]);
        Self { fast, counts, symbols, single }
    }

    fn read(&self, r: &mut Reader) -> Result<usize, Bad> {
        if let Some(s) = self.single {
            return Ok(s as usize);
        }
        let byte = |k: usize| r.data.get((r.at >> 3) + k).copied().unwrap_or(0) as usize;
        let (sym, len) = self.fast[((byte(0) | byte(1) << 8) >> (r.at & 7)) & 511];
        if len > 0 {
            r.at += len as usize;
            return if r.at > r.data.len() * 8 { Err(SHORT) } else { Ok(sym as usize) };
        }
        let (mut code, mut first, mut index) = (0u32, 0u32, 0u32);
        for len in 1..16 {
            code |= r.bits(1)? as u32;
            let n = self.counts[len];
            if code < first + n {
                return Ok(self.symbols[(index + code - first) as usize] as usize);
            }
            index += n;
            first = (first + n) << 1;
            code <<= 1;
        }
        Err(BROKEN)
    }
}

fn read_code(r: &mut Reader, alphabet: usize) -> Result<Code, Bad> {
    let mut lens = vec![0u8; alphabet];
    let kind = r.bits(2)?;
    if kind == 1 {
        let n = r.bits(2)? + 1;
        let width = usize::BITS - (alphabet - 1).leading_zeros();
        let mut syms = Vec::new();
        for _ in 0..n {
            let s = r.bits(width)?;
            if s >= alphabet || syms.contains(&s) {
                return Err(BROKEN);
            }
            syms.push(s);
        }
        let shape: &[u8] = match n {
            1 => &[1],
            2 => &[1, 1],
            3 => &[1, 2, 2],
            _ if r.bits(1)? == 1 => &[1, 2, 3, 3],
            _ => &[2, 2, 2, 2],
        };
        syms.iter().zip(shape).for_each(|(s, l)| lens[*s] = *l);
        return Ok(Code::new(&lens));
    }
    let mut cl = [0u8; 18];
    let mut space = 32i32;
    for &k in &LENGTH_ORDER[kind..] {
        if space <= 0 {
            break;
        }
        cl[k] = match r.bits(2)? {
            0 => 0,
            2 => 3,
            1 => 4,
            _ if r.bits(1)? == 0 => 2,
            _ if r.bits(1)? == 0 => 1,
            _ => 5,
        };
        if cl[k] > 0 {
            space -= 32 >> cl[k];
        }
    }
    let code = Code::new(&cl);
    if space < 0 || (space > 0 && code.single.is_none()) {
        return Err(BROKEN);
    }
    let (mut i, mut previous, mut space) = (0usize, 8u8, 32_768i32);
    let (mut repeat, mut repeated) = (0usize, 99u8);
    while i < alphabet && space > 0 {
        let sym = code.read(r)?;
        if sym < 16 {
            lens[i] = sym as u8;
            i += 1;
            repeat = 0;
            if sym > 0 {
                previous = sym as u8;
                space -= 32_768 >> sym;
            }
            continue;
        }
        let (value, bits) = if sym == 16 { (previous, 2) } else { (0, 3) };
        if repeated != value {
            repeat = 0;
        }
        repeated = value;
        let old = repeat;
        if repeat > 0 {
            repeat = (repeat - 2) << bits;
        }
        repeat += r.bits(bits)? + 3;
        let n = repeat - old;
        if i + n > alphabet {
            return Err(BROKEN);
        }
        lens[i..i + n].fill(value);
        i += n;
        if value > 0 {
            space -= (n as i32) << (15 - value);
        }
    }
    if space != 0 {
        return Err(BROKEN);
    }
    Ok(Code::new(&lens))
}

/// Which code each context uses.
fn read_map(r: &mut Reader, size: usize) -> Result<(Vec<u8>, usize), Bad> {
    let trees = r.count()?;
    let mut map = vec![0u8; size];
    if trees == 1 {
        return Ok((map, 1));
    }
    let runs = if r.bits(1)? == 1 { r.bits(4)? + 1 } else { 0 };
    let code = read_code(r, trees + runs)?;
    let mut i = 0;
    while i < size {
        let s = code.read(r)?;
        if s > 0 && s <= runs {
            i += (1 << s) + r.bits(s as u32)?;
            if i > size {
                return Err(BROKEN);
            }
        } else {
            map[i] = if s == 0 { 0 } else { (s - runs) as u8 };
            i += 1;
        }
    }
    if r.bits(1)? == 1 {
        let mut order: Vec<u8> = (0..=255).collect();
        for m in &mut map {
            let v = order.remove(*m as usize);
            order.insert(0, v);
            *m = v;
        }
    }
    Ok((map, trees))
}

/// The block types of literals, commands or distances.
struct Blocks {
    types: usize,
    codes: Option<(Code, Code)>,
    now: usize,
    before: usize,
    left: usize,
}

impl Blocks {
    fn length(r: &mut Reader, code: &Code) -> Result<usize, Bad> {
        const T: [(usize, u32); 26] = [(1, 2), (5, 2), (9, 2), (13, 2), (17, 3), (25, 3), (33, 3), (41, 3), (49, 4), (65, 4), (81, 4), (97, 4), (113, 5), (145, 5), (177, 5), (209, 5), (241, 6), (305, 6), (369, 7), (497, 8), (753, 9), (1265, 10), (2289, 11), (4337, 12), (8433, 13), (16625, 24)];
        let (base, bits) = T[code.read(r)?];
        Ok(base + r.bits(bits)?)
    }

    fn new(r: &mut Reader) -> Result<Self, Bad> {
        let types = r.count()?;
        let mut b = Self { types, codes: None, now: 0, before: 1, left: usize::MAX };
        if types > 1 {
            let kinds = read_code(r, types + 2)?;
            let lengths = read_code(r, 26)?;
            b.left = Self::length(r, &lengths)?;
            b.codes = Some((kinds, lengths));
        }
        Ok(b)
    }

    fn step(&mut self, r: &mut Reader) -> Result<(), Bad> {
        if self.left == 0 {
            let (kinds, lengths) = self.codes.as_ref().ok_or(BROKEN)?;
            let next = match kinds.read(r)? {
                0 => self.before,
                1 => (self.now + 1) % self.types,
                n => n - 2,
            };
            self.before = std::mem::replace(&mut self.now, next);
            self.left = Self::length(r, lengths)?;
        }
        self.left -= 1;
        Ok(())
    }
}

/// The context of a literal from the two bytes before it.
fn literal_context(mode: usize, p1: u8, p2: u8) -> usize {
    let signed = |c: u8| match c {
        0 => 0,
        1..=15 => 1,
        16..=63 => 2,
        64..=127 => 3,
        128..=191 => 4,
        192..=239 => 5,
        240..=254 => 6,
        255 => 7,
    };
    match mode {
        0 => (p1 & 63) as usize,
        1 => (p1 >> 2) as usize,
        2 => {
            let last = match p1 {
                b'\t' | b'\n' | b'\r' => 4,
                0..=31 | 127 => 0,
                b' ' => 8,
                b'"' | b'\'' => 16,
                b'%' => 20,
                b'(' | b'<' | b'[' | b'{' => 24,
                b')' | b'>' | b']' | b'}' => 28,
                b',' | b':' | b';' => 32,
                b'.' => 36,
                b'=' => 40,
                b'0'..=b'9' => 44,
                b'A' | b'E' | b'I' | b'O' | b'U' => 48,
                b'A'..=b'Z' => 52,
                b'a' | b'e' | b'i' | b'o' | b'u' => 56,
                b'a'..=b'z' => 60,
                128..=191 => (p1 & 1) as usize,
                192..=255 => 2 + (p1 & 1) as usize,
                _ => 12,
            };
            last | match p2 {
                b'0'..=b'9' | b'A'..=b'Z' | 224..=255 => 2,
                b'a'..=b'z' => 3,
                b'!'..=b'~' => 1,
                _ => 0,
            }
        }
        _ => signed(p1) << 3 | signed(p2),
    }
}

/// A word of the static dictionary with its transform applied.
fn dictionary_word(len: usize, id: usize, out: &mut Vec<u8>) -> Result<(), Bad> {
    let bits = DICT_BITS.get(len).copied().filter(|b| *b > 0).ok_or(BROKEN)?;
    let start: usize = (4..len).map(|n| n << DICT_BITS[n]).sum::<usize>() + (id & ((1 << bits) - 1)) * len;
    let (before, how, after) = *TRANSFORMS.get(id >> bits).ok_or(BROKEN)?;
    let mut word = DICTIONARY[start..start + len].to_vec();
    match how {
        1..=9 => word.truncate(len.saturating_sub(how as usize)),
        12..=20 => drop(word.drain(..(how as usize - 11).min(len))),
        10 | 11 => {
            let mut i = 0;
            while i < word.len() {
                let (at, flip, step) = match word[i] {
                    b'a'..=b'z' => (i, 32, 1),
                    0..=191 => (i, 0, 1),
                    192..=223 => (i + 1, 32, 2),
                    _ => (i + 2, 5, 3),
                };
                if let Some(b) = word.get_mut(at) {
                    *b ^= flip;
                }
                i += step;
                if how == 10 {
                    break;
                }
            }
        }
        _ => {}
    }
    out.extend_from_slice(AFFIXES[before as usize]);
    out.extend_from_slice(&word);
    out.extend_from_slice(AFFIXES[after as usize]);
    Ok(())
}

/// Unpack a Brotli stream; `limit` is the most bytes it may produce.
pub fn decompress(data: &[u8], limit: usize) -> Result<Vec<u8>, String> {
    unpack(data, limit).map_err(str::to_string)
}

fn unpack(data: &[u8], limit: usize) -> Result<Vec<u8>, Bad> {
    let mut r = Reader { data, at: 0 };
    let window_bits = if r.bits(1)? == 0 {
        16
    } else {
        match r.bits(3)? {
            0 => match r.bits(3)? {
                0 => 17,
                1 => return Err(BROKEN),
                n => 8 + n,
            },
            n => 17 + n,
        }
    };
    let window = (1usize << window_bits) - 16;
    let mut out: Vec<u8> = Vec::new();
    let mut ring = [4usize, 11, 15, 16];
    loop {
        let last = r.bits(1)? == 1;
        if last && r.bits(1)? == 1 {
            return Ok(out);
        }
        let nibbles = r.bits(2)? as u32 + 4;
        if nibbles == 7 {
            if r.bits(1)? == 1 {
                return Err(BROKEN);
            }
            let n = r.bits(2)? as u32;
            let skip = if n == 0 { 0 } else { r.bits(n * 8)? + 1 };
            r.at = (r.at.div_ceil(8) + skip) * 8;
            continue;
        }
        let size = r.bits(nibbles * 4)? + 1;
        let end = out.len() + size;
        if end > limit {
            return Err("the Brotli data is larger than the font says");
        }
        if !last && r.bits(1)? == 1 {
            let at = r.at.div_ceil(8);
            out.extend_from_slice(data.get(at..at + size).ok_or(SHORT)?);
            r.at = (at + size) * 8;
            continue;
        }
        let mut lit = Blocks::new(&mut r)?;
        let mut cmd = Blocks::new(&mut r)?;
        let mut dist = Blocks::new(&mut r)?;
        let postfix = r.bits(2)? as u32;
        let direct = r.bits(4)? << postfix;
        let modes: Vec<usize> = (0..lit.types).map(|_| r.bits(2)).collect::<Result<_, _>>()?;
        let (lit_map, lit_trees) = read_map(&mut r, 64 * lit.types)?;
        let (dist_map, dist_trees) = read_map(&mut r, 4 * dist.types)?;
        let lits: Vec<Code> = (0..lit_trees).map(|_| read_code(&mut r, 256)).collect::<Result<_, _>>()?;
        let cmds: Vec<Code> = (0..cmd.types).map(|_| read_code(&mut r, 704)).collect::<Result<_, _>>()?;
        let dists: Vec<Code> = (0..dist_trees).map(|_| read_code(&mut r, 16 + direct + (48 << postfix))).collect::<Result<_, _>>()?;
        while out.len() < end {
            cmd.step(&mut r)?;
            let sym = cmds[cmd.now].read(&mut r)?;
            let (ins, copy) = if sym < 128 { (0, sym >> 6) } else { CELLS[(sym >> 6) - 2] };
            let (insert, copy) = (INSERT[ins * 8 + (sym >> 3 & 7)], COPY[copy * 8 + (sym & 7)]);
            let insert = insert.0 as usize + r.bits(insert.1)?;
            let len = copy.0 as usize + r.bits(copy.1)?;
            if out.len() + insert > end {
                return Err(BROKEN);
            }
            for _ in 0..insert {
                lit.step(&mut r)?;
                let n = out.len();
                let (p1, p2) = (if n > 0 { out[n - 1] } else { 0 }, if n > 1 { out[n - 2] } else { 0 });
                let tree = lit_map[lit.now * 64 + literal_context(modes[lit.now], p1, p2)];
                out.push(lits[tree as usize].read(&mut r)? as u8);
            }
            if out.len() >= end {
                break;
            }
            let mut code = 0;
            let mut distance = ring[0];
            if sym >= 128 {
                dist.step(&mut r)?;
                code = dists[dist_map[dist.now * 4 + (len - 2).min(3)] as usize].read(&mut r)?;
                distance = if code < 16 {
                    recent_distance(&ring, code).ok_or(BROKEN)?
                } else if code < 16 + direct {
                    code - 15
                } else {
                    let c = code - direct - 16;
                    let bits = 1 + (c >> (postfix + 1)) as u32;
                    let base = ((2 + (c >> postfix & 1)) << bits) - 4;
                    ((base + r.bits(bits)?) << postfix) + (c & ((1 << postfix) - 1)) + direct + 1
                };
            }
            let reach = out.len().min(window);
            if distance > reach {
                dictionary_word(len, distance - reach - 1, &mut out)?;
                if out.len() > end {
                    return Err(BROKEN);
                }
                continue;
            }
            if code != 0 {
                ring = [distance, ring[0], ring[1], ring[2]];
            }
            if out.len() + len > end {
                return Err(BROKEN);
            }
            for _ in 0..len {
                out.push(out[out.len() - distance]);
            }
        }
        if last {
            return Ok(out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn samples() -> Vec<Vec<u8>> {
        let mut seed = 7u32;
        let mut noise = |n: usize, m: u32| -> Vec<u8> {
            (0..n).map(|_| { seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223); ((seed >> 16) % m) as u8 }).collect()
        };
        let text = "A quick brown fox jumps over the lazy dog, twice. ".repeat(400).into_bytes();
        vec![vec![], vec![9], vec![0; 70_000], b"abcabcabcabcabcabd".to_vec(), (0..=255).collect(), noise(200_000, 256), noise(90_000, 5), text]
    }

    #[test]
    fn brotli_gives_back_every_byte() {
        for s in samples() {
            let packed = compress(&s, &[s.len() / 3, s.len() / 2]);
            assert!(packed.len() < s.len() + s.len() / 500 + 700);
            assert_eq!(decompress(&packed, s.len()).unwrap(), s);
        }
        assert!(compress(&samples()[7], &[]).len() < 200);
    }

    #[test]
    fn literal_contexts_match_the_format() {
        let row: Vec<usize> = (32..64).map(|c| literal_context(2, c, 0)).collect();
        assert_eq!(row, [8, 12, 16, 12, 12, 20, 12, 16, 24, 28, 12, 12, 32, 12, 36, 12, 44, 44, 44, 44, 44, 44, 44, 44, 44, 44, 32, 32, 24, 40, 28, 12]);
        let second: Vec<usize> = [0, 32, 33, 48, 58, 65, 91, 97, 123, 127, 128, 192, 224].iter().map(|c| literal_context(2, 0, *c)).collect();
        assert_eq!(second, [0, 0, 1, 2, 1, 2, 1, 3, 1, 0, 0, 0, 2]);
    }

    #[test]
    fn zlib_gives_back_every_byte() {
        for s in samples() {
            let packed = zlib(&s);
            assert_eq!(crate::trace::inflate(&packed[2..], s.len().max(1)).unwrap(), s);
        }
    }

    #[test]
    fn damaged_streams_are_refused_and_never_hang() {
        let good = compress(&samples()[7], &[]);
        for i in 0..good.len() {
            let mut bad = good.clone();
            bad[i] ^= 0x55;
            let _ = decompress(&bad, 1 << 16);
            assert!(decompress(&good[..i], 1 << 16).is_err());
        }
    }
}
