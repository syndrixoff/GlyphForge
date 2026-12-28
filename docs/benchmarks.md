# Benchmarks

Measured on 26 December 2026 on one Linux computer, with an unoptimised debug build of GlyphForge. A release build is faster.

## Open a font and export it as TTF

| Font | Tool | Seconds | Peak MB | Size KB | Glyphs | Characters | Wrong widths | Worst area | Features |
|---|---|---|---|---|---|---|---|---|---|
| NotoSans-Regular.ttf | GlyphForge | 0.22 | 36 | 472 | 3884 of 3884 | 2965 of 2965 | 0 | 0.16% | 28 of 28 |
| NotoSans-Regular.ttf | FontForge | 0.08 | 61 | 643 | 3886 of 3884 | 2965 of 2965 | 0 | 0.00% | 28 of 28 |
| NotoSans-Regular.ttf | fontTools | 0.54 | 50 | 607 | 3884 of 3884 | 2965 of 2965 | 0 | 0.00% | 28 of 28 |
| NotoSansTamil-Regular.ttf | GlyphForge | 0.02 | 14 | 57 | 244 of 244 | 147 of 147 | 0 | 0.01% | 9 of 9 |
| NotoSansTamil-Regular.ttf | FontForge | 0.03 | 38 | 75 | 246 of 244 | 147 of 147 | 0 | 0.00% | 9 of 9 |
| NotoSansTamil-Regular.ttf | fontTools | 0.10 | 25 | 72 | 244 of 244 | 147 of 147 | 0 | 0.00% | 9 of 9 |
| LiberationSans-Regular.ttf | GlyphForge | 0.12 | 28 | 279 | 2620 of 2620 | 2327 of 2327 | 0 | 0.09% | 7 of 7 |
| LiberationSans-Regular.ttf | FontForge | 0.05 | 47 | 396 | 2620 of 2620 | 2327 of 2327 | 0 | 0.00% | 7 of 7 |
| LiberationSans-Regular.ttf | fontTools | 0.25 | 36 | 355 | 2620 of 2620 | 2327 of 2327 | 0 | 0.00% | 7 of 7 |

"Wrong widths" counts glyphs whose advance changed. "Worst area" is the largest change of filled area in any glyph; ours comes from rounding coordinates and rebuilding contours. FontForge and fontTools copy TrueType data more directly.

```bash
python -I benchmarks/run.py path/to/Font.ttf
```

The script needs fontTools and a built `glyphforge-codemode`. It uses FontForge if it is installed.

## FontLab 9

Run under Wine and measured for the export only, so the times are **not directly comparable** with the table above. Noto Sans, 3,884 glyphs:

| Export | Seconds | Size KB | Glyphs | Characters | Features | Worst area |
|---|---|---|---|---|---|---|
| TTF | 0.9 to 3.2 | 617 to 619 | 3884 of 3884 | 2965 of 2965 | 28 of 28 | 0.00% |
| OTF | 4.4 to 6.2 | 396 | 3884 of 3884 | 2965 of 2965 | 28 of 28 | 0.00% |

## Web fonts

Size in bytes. "Google" is `woff2_compress` on the same TTF.

| Font | TTF | WOFF | WOFF2 | WOFF2 by Google |
|---|---|---|---|---|
| Noto Sans | 627,476 | 261,992 | 185,828 | 160,176 |
| Liberation Sans | 380,604 | 158,596 | 108,388 | 94,948 |
| Noto Sans Tamil | 69,372 | 24,200 | 19,544 | 17,868 |

Our files are 9 to 16% larger than Google's. `woff2_decompress` turns all three back into fonts with identical glyphs and tables. In the other direction, 78 WOFF and WOFF2 files were opened with GlyphForge and with Google's or fontTools' decoder: 77 gave the same export. The last one exposed a crash, which is fixed and now has its own test.

## Correctness checks

| Check | Result |
|---|---|
| Inter variable, exported again | 0 wrong widths; bounds within 1 unit; 1.13 MB against 0.86 MB for the original |
| Kerning of Inter at two in-between locations | 0 of 65,184 pairs off by more than 1 unit |
| `CFF2` fonts at two locations against the fontTools instancer | 12 fonts, among them Cantarell and Source Code: 0.0 units off |
| `CFF2` fonts opened and exported as `CFF2`, against the original at up to 36 locations | 20 fonts, among them Source Sans, Cantarell and Source Han: within 1 unit |
| Inter as variable OTF against variable TTF | bounds within 2 units, area within 0.3%; 1.24 MB, 473 KB as WOFF2 |
| MutatorSans from Designspace against its official TTF at 5 locations | the same area for every glyph except `.notdef` |
| Static instance against the fontTools instancer | bounds within 1 unit, area within 0.64% |
| Inter through Designspace and through Glyphs | 0 kerning pairs changed; outlines within 0.45 unit |
| fontTools feature-code test files | 137 of 137 give the same rules |
| UFO files from the reference projects | 141 of 141 open; 1,608 glyphs, no differences |
| Glyphs and Type 1 files from the reference projects | 394 of 417 open; 21 of the rest are damaged or CID files that fontTools also refuses, 2 have no masters |

The reference projects are not part of the repository. To repeat these checks, clone them into `references/`.
