//! Opens many damaged copies of small fonts: every one must give an answer soon, never a panic.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use crate::model::{FontProject, Pt};

/// What reading one small font may hold in memory at a time.
const MAX_MEMORY: isize = 64 << 20;

/// The allocator of the tests. A thread that reads a damaged font is stopped at `MAX_MEMORY`,
/// before it takes the memory of the whole machine.
struct Counted;

#[global_allocator]
static COUNTED: Counted = Counted;

thread_local! {
    /// Whether this thread is counted, the bytes it holds, and the most it held.
    static HELD: Cell<(bool, isize, isize)> = const { Cell::new((false, 0, 0)) };
    /// Set when the thread is stopped for its memory. It never goes on.
    static STOPPED: Cell<Option<&'static AtomicBool>> = const { Cell::new(None) };
}

fn count(bytes: isize) {
    let (on, held, most) = HELD.try_with(Cell::get).unwrap_or_default();
    if !on {
        return;
    }
    let held = held + bytes;
    HELD.set((true, held, most.max(held)));
    if held > MAX_MEMORY {
        // An allocator may not panic, and an abort would hide which font it was.
        if let Some(flag) = STOPPED.try_with(Cell::get).ok().flatten() {
            flag.store(true, Ordering::SeqCst);
        }
        loop {
            std::thread::park();
        }
    }
}

// SAFETY: all work is done by the system allocator; counting does not allocate.
unsafe impl GlobalAlloc for Counted {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        count(l.size() as isize);
        unsafe { System.alloc(l) }
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        count(l.size() as isize);
        unsafe { System.alloc_zeroed(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        count(-(l.size() as isize));
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, size: usize) -> *mut u8 {
        count(size as isize - l.size() as isize);
        unsafe { System.realloc(p, l, size) }
    }
}

/// A small repeatable random number source.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, below: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as usize % below.max(1)
    }
}

/// A font with every kind of table the exporters write: components, kerning by class, marks,
/// substitutions with context, colours, instructions and variations.
fn font() -> FontProject {
    let mut p = crate::opentype::seed_demo_project();
    for m in ["Thin", "Regular", "Black"] {
        let part = crate::model::Element::component("O", "O", Pt::new(40.0, 10.0));
        let layer = crate::model::GlyphLayer::new(m, 900.0, vec![part]);
        p.glyphs.entry("Oslash".into()).or_insert_with(|| crate::model::Glyph::new("Oslash", Some(0xD8))).layers.insert(m.into(), layer);
        let mark = crate::model::Element::outline("mark", vec![crate::model::Contour::rect(0.0, 900.0, 200.0, 100.0)]);
        let layer = crate::model::GlyphLayer::new(m, 0.0, vec![mark]);
        p.glyphs.entry("acutecomb".into()).or_insert_with(|| crate::model::Glyph::new("acutecomb", Some(0x301))).layers.insert(m.into(), layer);
    }
    let code = "languagesystem DFLT dflt; languagesystem latn dflt; languagesystem latn TRK;
        markClass [acutecomb] <anchor 100 900> @TOP;
        lookup swap { sub A by O; } swap;
        feature liga { sub A O by Oslash; } liga;
        feature calt { ignore sub dollar A' O; sub [O dollar] A' lookup swap [A O]; } calt;
        feature salt { sub A from [O dollar]; } salt;
        feature ccmp { sub Oslash by O A; } ccmp;
        feature kern { pos A O -60; pos [A O] [dollar Oslash] -20; } kern;
        feature mark { pos base [A O] <anchor 400 1400> mark @TOP; pos ligature Oslash <anchor 1 2> mark @TOP ligComponent <anchor 3 4> mark @TOP; } mark;
        feature curs { pos cursive A <anchor 0 0> <anchor 900 0>; } curs;";
    crate::fea::replace(&mut p, code).unwrap();
    crate::actions::run(&mut p, "color_add", "O #e5484d", &["A".into()]).unwrap();
    crate::actions::run(&mut p, "color_gradient", "0 linear #ffd60a #e5484d", &["A".into()]).unwrap();
    p
}

/// `(offset, length)` of the tables of a plain font, or the whole file for any other.
fn tables(d: &[u8]) -> Vec<(usize, usize)> {
    let word = |at: usize| u32::from_be_bytes([d[at], d[at + 1], d[at + 2], d[at + 3]]) as usize;
    if d.starts_with(b"wOF") {
        return vec![(0, d.len())];
    }
    (0..u16::from_be_bytes([d[4], d[5]]) as usize).map(|i| (word(20 + i * 16), word(24 + i * 16))).filter(|t| t.1 > 0).collect()
}

/// Gives `read` this many damaged copies of `d`.
pub(crate) fn spoil(d: &[u8], times: usize, mut read: impl FnMut(&[u8])) {
    let mut dice = Dice(0x9E37_79B9);
    for _ in 0..times {
        let mut bad = d.to_vec();
        for _ in 0..1 + dice.roll(4) {
            let at = dice.roll(bad.len());
            bad[at] = [0, 0xFF, dice.roll(256) as u8][dice.roll(3)];
        }
        bad.truncate(if dice.roll(6) == 0 { dice.roll(d.len()) } else { d.len() });
        read(&bad);
    }
}

fn damage(font: &[u8], dice: &mut Dice) -> Vec<u8> {
    let mut d = font.to_vec();
    if dice.roll(8) == 0 {
        d.truncate(dice.roll(font.len()));
        return d;
    }
    let tables = tables(font);
    for _ in 0..1 + dice.roll(4) {
        // Small tables are hit as often as large ones, and their heads, with the counts, more often.
        let (at, len) = tables[dice.roll(tables.len())];
        let at = at + if dice.roll(2) == 0 { dice.roll(len.min(48)) } else { dice.roll(len) };
        d[at] = match dice.roll(4) {
            0 => 0xFF,
            1 => 0,
            2 => d[at] ^ (1 << dice.roll(8)),
            _ => dice.roll(256) as u8,
        };
    }
    d
}

/// Every table of a font with the largest number at each place of its head, one at a time.
fn largest(font: &[u8], number: usize) -> Option<Vec<u8>> {
    let (at, _) = tables(font).into_iter().flat_map(|(at, len)| (0..len.min(64) / 2).map(move |i| (at + i * 2, 2))).nth(number)?;
    let mut d = font.to_vec();
    d[at..at + 2].fill(0xFF);
    Some(d)
}

/// Where a table of a plain font starts.
fn table(d: &[u8], tag: &[u8; 4]) -> usize {
    let at = (12..).step_by(16).find(|&i| &d[i..i + 4] == tag).unwrap() + 8;
    u32::from_be_bytes([d[at], d[at + 1], d[at + 2], d[at + 3]]) as usize
}

#[test]
fn a_count_beyond_its_table_is_noted_and_ends_soon() {
    let mut font = crate::ttf_compiler::compile_static_ttf(&font(), "Regular");
    let gpos = table(&font, b"GPOS");
    let scripts = gpos + u16::from_be_bytes([font[gpos + 4], font[gpos + 5]]) as usize;
    font[scripts] = 0xFF;
    let (tell, hear) = mpsc::channel();
    std::thread::spawn(move || tell.send(crate::importers::import_ttf_bytes(&font)));
    let p = hear.recv_timeout(Duration::from_secs(20)).expect("no answer").unwrap();
    assert!(p.notes[0].contains("damaged"), "{:?}", p.notes);
    assert_eq!(p.glyphs["A"].layers.len(), 1);
    // A sound font opened next has no notes.
    assert!(crate::importers::import_ttf_bytes(&crate::ttf_compiler::compile_static_ttf(&self::font(), "Regular")).unwrap().notes.is_empty());
}

#[test]
fn a_side_bearing_far_from_the_outline_moves_it() {
    let mut font = crate::ttf_compiler::compile_static_ttf(&font(), "Regular");
    let names = crate::importers::import_ttf_bytes(&font).unwrap().glyph_order;
    let gid = names.iter().position(|n| n == "A").unwrap();
    let (hmtx, loca, glyf) = (table(&font, b"hmtx"), table(&font, b"loca"), table(&font, b"glyf"));
    let at = loca + gid * 4;
    let glyph = glyf + u32::from_be_bytes([font[at], font[at + 1], font[at + 2], font[at + 3]]) as usize;
    let was = crate::importers::import_ttf_bytes(&font).unwrap().glyphs["A"].layers["Regular"].lsb();
    font[hmtx + gid * 4 + 2..][..2].copy_from_slice(&32000i16.to_be_bytes());
    font[glyph + 2..][..2].copy_from_slice(&(-32000i16).to_be_bytes());
    let p = crate::importers::import_ttf_bytes(&font).unwrap();
    assert_eq!(p.glyphs["A"].layers["Regular"].lsb(), was + 64000.0);
}

#[test]
fn parts_that_hold_each_other_end_soon() {
    let mut p = font();
    let layer = p.glyphs.get_mut("Oslash").unwrap().layers.get_mut("Regular").unwrap();
    layer.elements = (0..12).map(|i| crate::model::Element::component("O", "O", Pt::new(40.0 * i as f32, 10.0))).collect();
    let mut font = crate::ttf_compiler::compile_static_ttf(&p, "Regular");
    let names = crate::importers::import_ttf_bytes(&font).unwrap().glyph_order;
    let gid = names.iter().position(|n| n == "Oslash").unwrap();
    let at = table(&font, b"loca") + gid * 4;
    let mut part = table(&font, b"glyf") + u32::from_be_bytes([font[at], font[at + 1], font[at + 2], font[at + 3]]) as usize;
    assert_eq!(font[part..part + 2], [0xFF, 0xFF], "a composite glyph");
    part += 10;
    loop {
        let flags = font[part + 1];
        // The last part stays an `O`, so there are points to multiply.
        if flags & 0x20 == 0 {
            break;
        }
        font[part + 2..part + 4].copy_from_slice(&(gid as u16).to_be_bytes());
        part += if flags & 1 != 0 { 8 } else { 6 };
    }
    let mut failed = Vec::new();
    read_copies("nested parts", 1, 1, &mut failed, move |_| font.clone());
    assert!(failed.is_empty(), "{failed:?}");
}

#[test]
fn damaged_fonts_open_or_fail_soon() {
    let p = font();
    let ttf = crate::ttf_compiler::compile_static_ttf_hinted(&p, "Regular");
    let otf = crate::otf_cff::compile_static_otf(&p, "Regular");
    let samples = [
        ("woff", crate::woff::encode_woff1(&otf).unwrap()),
        ("woff2", crate::woff::encode_woff2(&ttf).unwrap()),
        ("ttf", ttf),
        ("otf", otf),
        ("variable ttf", crate::ttf_compiler::try_compile_variable_ttf(&p).unwrap()),
        ("variable otf", crate::ttf_compiler::try_compile_variable_otf(&p).unwrap()),
    ];
    for (kind, font) in &samples {
        let notes = crate::importers::import_ttf_bytes(font).unwrap().notes;
        assert!(notes.is_empty(), "the sound {kind} has notes: {notes:?}");
    }
    // More rounds for a longer search: GLYPHFORGE_DAMAGE=20000 cargo test damaged_fonts
    let rounds: u64 = std::env::var("GLYPHFORGE_DAMAGE").ok().and_then(|v| v.parse().ok()).unwrap_or(60);
    let mut failed = Vec::new();
    for (kind, font) in samples {
        let font = std::sync::Arc::new(font);
        let rounds = rounds + (0..).take_while(|n| largest(&font, *n).is_some()).count() as u64;
        let mut next = 1;
        while next <= rounds && failed.len() < 5 {
            let font = font.clone();
            next = read_copies(kind, next, rounds, &mut failed, move |seed| {
                largest(&font, seed as usize - 1).unwrap_or_else(|| damage(&font, &mut Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15))))
            });
        }
    }
    assert!(failed.is_empty(), "{} failures: {:#?}", failed.len(), failed);
}

/// Read the copies `from..=to` in a thread of their own, until one gives no answer.
/// Returns the seed to go on with.
fn read_copies(kind: &str, from: u64, to: u64, failed: &mut Vec<String>, copy: impl Fn(u64) -> Vec<u8> + Send + 'static) -> u64 {
    let (tell, hear) = mpsc::channel();
    let stopped: &AtomicBool = Box::leak(Box::default());
    std::thread::spawn(move || {
        STOPPED.set(Some(stopped));
        for seed in from..=to {
            let copy = copy(seed);
            let start = std::time::Instant::now();
            HELD.set((true, 0, 0));
            let ended = std::panic::catch_unwind(|| crate::importers::import_ttf_bytes(&copy).is_ok());
            let most = HELD.replace((false, 0, 0)).2;
            tell.send((seed, ended.is_ok(), most, start.elapsed())).ok();
        }
    });
    let (mut last, mut waited, mut most, mut slowest) = (from - 1, 0, (0, 0), (Duration::ZERO, 0));
    loop {
        match hear.recv_timeout(Duration::from_millis(100)) {
            Ok((seed, fine, bytes, time)) => {
                (last, waited) = (seed, 0);
                most = most.max((bytes, seed));
                slowest = slowest.max((time, seed));
                if !fine {
                    failed.push(format!("{kind}, seed {seed}: panic"));
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                waited += 1;
                let why = if stopped.load(Ordering::SeqCst) { "too much memory" } else { "no answer" };
                if why == "too much memory" || waited == 200 {
                    failed.push(format!("{kind}, seed {}: {why}", last + 1));
                    return last + 2;
                }
            }
        }
    }
    println!("{kind}: at most {} KB (seed {}), {:?} (seed {})", most.0 / 1024, most.1, slowest.0, slowest.1);
    to + 1
}

#[test]
fn a_reader_that_takes_too_much_memory_is_stopped() {
    let (tell, hear) = mpsc::channel::<()>();
    let stopped: &AtomicBool = Box::leak(Box::default());
    std::thread::spawn(move || {
        STOPPED.set(Some(stopped));
        HELD.set((true, 0, 0));
        let all: Vec<Vec<u8>> = (0..1000).map(|_| vec![1; 1 << 20]).collect();
        HELD.set((false, 0, 0));
        drop((all, tell));
    });
    assert_eq!(hear.recv_timeout(Duration::from_millis(500)), Err(mpsc::RecvTimeoutError::Timeout));
    assert!(stopped.load(Ordering::SeqCst));
}
