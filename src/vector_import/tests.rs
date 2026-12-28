use super::*;
use crate::geometry::signed_area;
use crate::model::Contour;

/// A one-page PDF with `content` as its drawing; `extra` goes into the page resources.
fn pdf(content: &[u8], filter: &str, resources: &str, more: &str) -> Vec<u8> {
    let mut out = format!("%PDF-1.5\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 200 200] >> endobj\n3 0 obj << /Type /Page /Parent 2 0 R /Contents 4 0 R /Resources << {} >> >> endobj\n4 0 obj << /Length {} {} >>\nstream\n", resources, content.len(), filter).into_bytes();
    out.extend_from_slice(content);
    out.extend_from_slice(format!("\nendstream endobj\n{}\ntrailer << /Root 1 0 R >>\n%%EOF", more).as_bytes());
    out
}

fn plain(content: &str) -> Vec<u8> {
    pdf(content.as_bytes(), "", "", "")
}

fn bounds(c: &[Contour]) -> (f32, f32, f32, f32) {
    let all = c.iter().filter_map(|c| c.bounds()).reduce(|a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3))).unwrap();
    (all.0.round(), all.1.round(), all.2.round(), all.3.round())
}

/// Outlines in the units of the file.
fn drawn(data: &[u8]) -> (Vec<Contour>, Vec<String>, &'static str) {
    let (mut art, kind) = read(data, None).unwrap();
    for n in art.contours.iter_mut().flat_map(|c| &mut c.nodes) {
        n.pt.x /= art.scale;
        n.pt.y /= art.scale;
    }
    (art.contours, art.notes, kind)
}

const SQUARE_WITH_HOLE: &str = "0 0 m 100 0 l 100 100 l 0 100 l h 25 25 m 75 25 l 75 75 l 25 75 l h f*";

#[test]
fn a_page_gives_outlines_with_their_holes_and_transforms() {
    let (c, notes, kind) = drawn(&plain(&format!("q 1 0 0 1 10 20 cm {} Q", SQUARE_WITH_HOLE)));
    assert_eq!((c.len(), kind), (2, "PDF"), "{:?}", notes);
    assert_eq!(bounds(&c), (0.0, 0.0, 100.0, 100.0));
    assert!(signed_area(&c[0]) * signed_area(&c[1]) < 0.0 && notes.is_empty(), "{:?}", notes);
    // The same from a packed stream, a form used twice, and ASCII85.
    let packed = crate::brotli::zlib(SQUARE_WITH_HOLE.as_bytes());
    assert_eq!(drawn(&pdf(&packed, "/Filter /FlateDecode", "", "")).0.len(), 2);
    let form = format!("5 0 obj << /Type /XObject /Subtype /Form /Matrix [1 0 0 1 0 0] /Length {} >>\nstream\n{}\nendstream endobj", SQUARE_WITH_HOLE.len(), SQUARE_WITH_HOLE);
    let (c, ..) = drawn(&pdf(b"/F Do q 1 0 0 1 200 0 cm /F Do Q", "", "/XObject << /F 5 0 R >>", &form));
    assert_eq!((c.len(), bounds(&c)), (4, (0.0, 0.0, 300.0, 100.0)));
    // The packed form of the rectangle `0 0 10 10 re f`.
    let (c, ..) = drawn(&pdf(b"<~0H`%l0ea_)0HbCI+D(~>", "/Filter /ASCII85Decode", "", ""));
    assert_eq!(bounds(&c), (0.0, 0.0, 10.0, 10.0));
}

#[test]
fn white_cuts_and_what_is_left_out_is_named() {
    let (c, notes, _) = drawn(&plain("1 g 0 0 200 200 re f 0 g 0 0 100 100 re f 1 g 25 25 50 50 re f BT (hi) Tj ET /S sh"));
    assert_eq!((c.len(), bounds(&c)), (2, (0.0, 0.0, 100.0, 100.0)), "{:?}", notes);
    let said = notes.join("; ");
    assert!(said.contains("white shapes") && said.contains("text") && said.contains("gradients"), "{}", said);
    // White alone is the drawing.
    let (c, notes, _) = drawn(&plain("1 g 0 0 10 10 re f"));
    assert!(c.len() == 1 && notes[0].contains("white as the only paint"), "{:?}", notes);
    // A stroke becomes a shape.
    let (c, ..) = drawn(&plain("10 w 0 50 m 100 50 l S"));
    assert_eq!(bounds(&c), (5.0, 0.0, 105.0, 10.0));
}

#[test]
fn pdf_errors_are_said_plainly() {
    let err = |d: &[u8]| read(d, None).err().unwrap_or_else(|| panic!("read: {:?}", String::from_utf8_lossy(&d[..d.len().min(200)])));
    assert!(err(b"%PDF-1.4\ntrailer << /Encrypt 9 0 R >>").contains("encrypted"));
    assert!(err(b"%PDF-1.4\n").contains("no page"));
    assert!(err(&pdf(b"xx", "/Filter /LZWDecode", "", "")).contains("LZWDecode"));
    assert!(err(&pdf(b"xxxxxxxx", "/Filter /FlateDecode", "", "")).contains("damaged"));
    assert!(read(&plain("0 0 1 1 re f"), Some(3)).err().unwrap().contains("there is no page 3"));
    assert!(err(&plain("0 0 m 5 l f")).contains("too few"));
    assert!(err(&plain("1e30 0 m 0 0 l f")).contains("too large"));
    assert!(err(b"GIF89a").contains("not an SVG, PDF"));
    // Forms that draw each other end.
    let form = "5 0 obj << /Subtype /Form /Resources << /XObject << /F 5 0 R >> >> /Length 11 >>\nstream\n/F Do /F Do\nendstream endobj";
    assert!(err(&pdf(b"/F Do", "", "/XObject << /F 5 0 R >>", form)).contains("deeply"));
    // Deep values, many crossing lines and many segments are refused.
    assert!(err(&[b"%PDF-1.4\n1 0 obj ".to_vec(), vec![b'['; 100_000]].concat()).contains("deeply"));
    let crossing: String = (0..1500).map(|i| format!("0 {i} m 1500 {} l ", 1500 - i)).collect::<String>() + "f";
    assert!(err(&plain(&crossing)).contains("cross or crowd"));
    assert!(err(&plain(&("0 0 m ".to_string() + &"1 1 l ".repeat(30_000) + "f"))).contains("20000"));
}

const CAIRO_LIKE: &str = "%!PS-Adobe-3.0 EPSF-3.0
%%BoundingBox: 0 0 100 100
%%BeginProlog
10 dict begin
/m { moveto } bind def /l { lineto } bind def /h { closepath } bind def
/f* { eofill } bind def /q { gsave } bind def /Q { grestore } bind def
/cm { 6 array astore concat } bind def
/box { exch dup neg 3 1 roll 5 3 roll moveto 0 rlineto 0 exch rlineto 0 rlineto closepath } bind def
%%EndProlog
q 2 0 0 2 0 0 cm 0 0 m 50 0 l 50 50 l 0 50 l h 10 10 30 30 box f* Q
showpage
end
%%EOF
";

const OLD_ILLUSTRATOR: &str = "%!PS-Adobe-3.0
%%Creator: Adobe Illustrator(R) 8.0
%%BoundingBox: 0 0 100 100
%%BeginProlog
this prolog is not PostScript we would run } ) ]
%%EndProlog
%%BeginSetup
%%EndSetup
0 g
*u
0 0 m 100 0 L 100 100 L 0 100 L f
25 25 m 75 25 L 75 75 L 25 75 L f
*U
%%PageTrailer
%%Trailer
";

#[test]
fn eps_and_illustrator_files_are_drawn() {
    let (c, notes, kind) = drawn(CAIRO_LIKE.as_bytes());
    assert_eq!((c.len(), bounds(&c), kind), (2, (0.0, 0.0, 100.0, 100.0), "EPS"), "{:?}", notes);
    assert!(signed_area(&c[0]) * signed_area(&c[1]) < 0.0);
    let (c, notes, _) = drawn(OLD_ILLUSTRATOR.as_bytes());
    assert_eq!(c.len(), 2, "{:?}", notes);
    assert!(signed_area(&c[0]) * signed_area(&c[1]) < 0.0);
    let (c, ..) = drawn(b"%!\n50 50 40 0 360 arc closepath fill 0 1 3 { 10 mul 0 moveto 5 0 rlineto 0 5 rlineto closepath } for fill");
    assert_eq!(bounds(&c), (0.0, 0.0, 90.0, 90.0));
    // With a preview in front.
    let ps = CAIRO_LIKE.as_bytes();
    let mut binary = vec![0xC5, 0xD0, 0xD3, 0xC6, 12, 0, 0, 0];
    binary.extend((ps.len() as u32).to_le_bytes());
    binary.extend_from_slice(ps);
    assert_eq!(drawn(&binary).0.len(), 2);
}

#[test]
fn postscript_that_cannot_be_read_ends_with_a_reason() {
    let err = |s: &str| read(format!("%!\n{}", s).as_bytes(), None).err().unwrap();
    assert!(err("fancyop").contains("`fancyop` is not read"));
    assert!(err("{ } loop").contains("too long"));
    assert!(err("/a { a } def a").contains("deeply"));
    assert!(err("{ 1 } loop").contains("overflows"));
    assert!(err(&"{".repeat(10_000)).contains("deeply"));
    assert!(err("{ 100000 array } loop").contains("overflows") || err("{ 100000 array pop } loop").contains("memory"));
    assert!(err("{ 65535 string pop } loop").contains("text or data"));
    assert!(err("{ gsave } loop").contains("too many times"));
    assert!(err("0 0 moveto { 1 1 lineto } loop").contains("20000"));
    assert!(err("0 0 1 1 100 100 image").contains("picture"));
    // An array that holds itself does no harm.
    assert!(read(b"%!\n1 array dup 0 2 index put pop", None).is_ok());
}

#[test]
fn damaged_files_end_in_an_error_or_a_drawing() {
    let packed = pdf(&crate::brotli::zlib(SQUARE_WITH_HOLE.as_bytes()), "/Filter /FlateDecode", "", "");
    for whole in [packed, plain(SQUARE_WITH_HOLE), CAIRO_LIKE.as_bytes().to_vec(), OLD_ILLUSTRATOR.as_bytes().to_vec()] {
        for cut in (0..whole.len()).step_by(3) {
            let _ = read(&whole[..cut], None);
        }
        let mut seed = 7u64;
        for _ in 0..600 {
            let mut d = whole.clone();
            for _ in 0..1 + seed % 4 {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                let at = (seed >> 33) as usize % d.len();
                d[at] = [b'9', b'(', b'{', b'[', b'<', b'-', b' ', (seed >> 7) as u8][(seed >> 5) as usize % 8];
            }
            let _ = read(&d, None);
        }
    }
}

#[test]
fn a_file_goes_into_a_glyph() {
    let file = std::env::temp_dir().join(format!("gf art {}.pdf", std::process::id()));
    std::fs::write(&file, plain(SQUARE_WITH_HOLE)).unwrap();
    let mut p = crate::opentype::seed_demo_project();
    let path = file.to_string_lossy().to_string();
    let r = crate::codemode::execute_script(&mut p, &format!("action(\"new_glyph\", \"art 600\"); import_svg(\"art\", \"{}#1\", 500)", path));
    assert!(r.ok, "{:?}", r.error);
    assert!(r.logs.iter().any(|l| l.starts_with("PDF into art: 1 shapes, 2 contours")), "{:?}", r.logs);
    let c: Vec<Contour> = p.glyphs["art"].layers.values().next().unwrap().all_contours().into_iter().cloned().collect();
    assert_eq!(bounds(&c).3 - bounds(&c).1, 500.0);
    let r = crate::codemode::execute_script(&mut p, &format!("import_svg(\"art\", \"{}#2\")", path));
    assert!(r.error.unwrap().contains("no page 2"));
    std::fs::remove_file(&file).unwrap();
    assert!(is_artwork("a.EPS") && is_artwork("a.pdf#3") && !is_artwork("a.ttf"));
}

/// Why a file was not read.
fn refused(data: &[u8]) -> String {
    read(data, None).err().unwrap_or_else(|| panic!("read: {:?}", String::from_utf8_lossy(&data[..data.len().min(200)])))
}

#[test]
fn files_that_repeat_themselves_end_quickly() {
    // Many packed objects that are all the same large value.
    let head: String = (0..2000).map(|i| format!("{} 0 ", 100 + i)).collect();
    let packed = format!("{head}[{}]", "0 ".repeat(100_000));
    let object = format!("9 0 obj << /Type /ObjStm /N 2000 /First {} /Length {} >>\nstream\n{packed}\nendstream endobj", head.len(), packed.len());
    assert!(refused(&pdf(b"", "", "", &object)).contains("too many values"));
    // One stream drawn over and over, though it gives nothing.
    let empty = format!("5 0 obj << /Subtype /Form /Filter /ASCIIHexDecode /Length 100001 >>\nstream\n>{}\nendstream endobj", " ".repeat(100_000));
    assert!(refused(&pdf("/F Do ".repeat(5000).as_bytes(), "", "/XObject << /F 5 0 R >>", &empty)).contains("same data"));
    // More pages in one list than any drawing has.
    let kids = format!("%PDF-1.4\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n2 0 obj << /Kids [{}] >> endobj", "3 0 R ".repeat(30_000));
    assert!(refused(kids.as_bytes()).contains("too many pages"));
}

#[test]
fn postscript_that_would_not_end_or_would_crash_is_refused() {
    let err = |s: &str| refused(format!("%!\n{s}").as_bytes());
    assert!(err("/e /exec load def mark 19000 {/e load} repeat exec").contains("deeply"));
    assert!(err("/s 65535 string def /i 0 def { s 0 i 256 mod put s 1 i 256 idiv put s cvn pop /i i 1 add def } loop").contains("too many names"));
    assert!(err("0 0 moveto 9990 {1 1 lineto} repeat {clip} loop").contains("too long"));
    assert!(err("mark 19000 {0} repeat { counttomark pop } loop").contains("too long"));
    assert!(err("0 0 moveto 1 1 199 { dup lineto } for 4999 { gsave fill grestore } repeat").contains("40000") );
    // Lines that cross everywhere cost too much to merge, filled or stroked.
    let star: String = (0..400u32).map(|i| format!("{} {} lineto ", i * 7919 % 1000, i * 104_729 % 997)).collect();
    assert!(err(&format!("0 0 moveto {star} stroke")).contains("cross or crowd"));
}

#[test]
fn many_white_shapes_stay_quick_and_spot_colours_are_ink() {
    let dots: String = (0..2000).map(|i| (i % 50 * 20, i / 50 * 20)).map(|(x, y)| format!("0 g {x} {y} 8 8 re f 1 g {} {} 4 4 re f ", x + 2, y + 2)).collect();
    let (c, ..) = drawn(&plain(&dots));
    assert_eq!(c.len(), 4000);
    let holes: String = (0..2000).map(|i| (i % 50 * 20, i / 50 * 20)).map(|(x, y)| format!("1 g {} {} 4 4 re f 0 g {x} {} 1 1 re f ", x + 2, y + 2, y + 9000)).collect();
    assert!(refused(&plain(&format!("0 0 1000 1000 re f {holes}"))).contains("too many white shapes"));
    // Full ink of a spot colour is not white.
    let (c, notes, _) = drawn(b"%!\n0 0 10 10 rectfill [/Separation /S /DeviceGray {}] setcolorspace 1 setcolor 20 0 10 10 rectfill");
    assert_eq!(c.len(), 2, "{notes:?}");
}

#[test]
fn a_turned_page_and_a_drawing_that_mentions_pdf() {
    let turned = String::from_utf8(plain("0 0 100 20 re f")).unwrap().replace("/Type /Page /Parent", "/Type /Page /Rotate 90 /Parent");
    let (c, ..) = drawn(turned.as_bytes());
    assert_eq!((bounds(&c).2, bounds(&c).3), (20.0, 100.0));
    let svg = b"<!-- made from %PDF-1.5 --><svg xmlns='http://www.w3.org/2000/svg'><rect width='4' height='4'/></svg>";
    assert_eq!(read(svg, None).unwrap().1, "SVG");
    // A later update wins over a packed object, and a packed update over an earlier one.
    let update = "8 0 obj << /Type /ObjStm /N 1 /First 4 /Length 30 >>\nstream\n4 0 << /Length 0 >>\nendstream endobj";
    assert!(read(&pdf(b"0 0 9 9 re f", "", "", update), None).unwrap().0.contours.is_empty());
}
