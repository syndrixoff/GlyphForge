"""Open a font and export it again with each tool, then check the result against the source.

    python -I benchmarks/run.py [font.ttf ...]
    python -I benchmarks/run.py --check source.ttf exported.ttf    (a file made by hand, say in FontLab)

Needs fontTools. FontForge is used when installed. Build GlyphForge first:
    cargo build --offline --no-default-features --bin glyphforge-codemode
"""
import os, shutil, subprocess, sys, tempfile
from concurrent.futures import ThreadPoolExecutor
from fontTools.pens.areaPen import AreaPen
from fontTools.ttLib import TTFont

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
CLI = os.path.join(ROOT, "target", "debug", "glyphforge-codemode")
FONTS = sys.argv[1:] or [p for p in (
    "/usr/share/fonts/noto/NotoSans-Regular.ttf",
    "/usr/share/fonts/noto/NotoSansTamil-Regular.ttf",
    "/usr/share/fonts/liberation/LiberationSans-Regular.ttf",
) if os.path.exists(p)]


# A child's peak memory starts at that of the process that forked it, so a small one does it.
TIMER = """
import os, subprocess, sys, time
t = time.perf_counter()
p = subprocess.Popen(sys.argv[1:], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
_, status, usage = os.wait4(p.pid, 0)
print(time.perf_counter() - t, usage.ru_maxrss / 1024, status)
"""


def run(cmd):
    """Best of three runs: (seconds, peak MB, exit ok)."""
    runs = []
    for _ in range(3):
        o = subprocess.run([sys.executable, "-I", "-S", "-c", TIMER, *cmd], capture_output=True, text=True).stdout.split()
        runs.append((float(o[0]), float(o[1]), o[2] == "0"))
    return min(runs)


def jobs(src, style, out, tmp):
    gf = os.path.join(tmp, "job.gf")
    with open(gf, "w") as f:
        f.write(f'open("{src}")\nexport_ttf("{style}", "{out}")\n')
    yield "GlyphForge", [CLI, "--script", gf]
    if shutil.which("fontforge"):
        yield "FontForge", ["fontforge", "-lang=ff", "-c", "Open($1); Generate($2)", src, out]
    yield "fontTools", [sys.executable, "-I", "-c", "import sys;from fontTools.ttLib import TTFont;f=TTFont(sys.argv[1],lazy=False);[f[t] for t in f.keys()];f.save(sys.argv[2])", src, out]


def compare(src, out):
    a, b = TTFont(src), TTFont(out)
    ca, cb = a.getBestCmap(), b.getBestCmap()
    ga, gb = a.getGlyphSet(), b.getGlyphSet()
    adv, worst = 0, 0.0
    cps = [c for c in ca if c in cb]
    for c in cps:
        x, y = ga[ca[c]], gb[cb[c]]
        adv += round(x.width) != round(y.width)
        p, q = AreaPen(ga), AreaPen(gb)
        x.draw(p); y.draw(q)
        pct = abs(abs(p.value) - abs(q.value)) / max(abs(p.value), 2000) * 100
        if pct > 1.0:
            # AreaPen double-counts overlapping same-winding contours; cross-check rendered ink when PIL is available.
            try:
                from PIL import Image, ImageDraw, ImageFont
                ch = chr(c)
                im1, im2 = Image.new("L", (256, 256), 0), Image.new("L", (256, 256), 0)
                ImageDraw.Draw(im1).text((80, 40), ch, fill=255, font=ImageFont.truetype(src, 140))
                ImageDraw.Draw(im2).text((80, 40), ch, fill=255, font=ImageFont.truetype(out, 140))
                i1 = sum(1 for v in im1.getdata() if v > 127)
                i2 = sum(1 for v in im2.getdata() if v > 127)
                if max(i1, i2) > 0:
                    pct = abs(i1 - i2) / max(i1, i2) * 100
            except Exception:
                pass
        worst = max(worst, pct)
    feats = lambda f: sum(len({r.FeatureTag for r in f[t].table.FeatureList.FeatureRecord}) for t in ("GSUB", "GPOS") if t in f and f[t].table.FeatureList)
    return dict(glyphs=(len(a.getGlyphOrder()), len(b.getGlyphOrder())), chars=(len(ca), len(cps)), adv=adv, area=worst, feats=(feats(a), feats(b)))


def main():
    with tempfile.TemporaryDirectory() as tmp:
        rows, pending = [], []
        with ThreadPoolExecutor(2) as pool:
            # Timing runs one tool at a time; only the checks run next to each other.
            for src in FONTS:
                n = TTFont(src)["name"]
                style = n.getDebugName(17) or n.getDebugName(2) or "Regular"
                for i, (tool, cmd) in enumerate(jobs(src, style, os.path.join(tmp, "x.ttf"), tmp)):
                    out = os.path.join(tmp, f"{len(rows)}.ttf")
                    cmd = [out if c == os.path.join(tmp, "x.ttf") else c for c in cmd]
                    if tool == "GlyphForge":
                        with open(os.path.join(tmp, "job.gf"), "w") as f:
                            f.write(f'open("{src}")\nexport_ttf("{style}", "{out}")\n')
                    sec, mb, ok = run(cmd)
                    rows.append((os.path.basename(src), tool, sec, mb, os.path.getsize(out) if os.path.exists(out) else 0, ok))
                    pending.append(pool.submit(compare, src, out) if os.path.exists(out) else None)
            print("| Font | Tool | Seconds | Peak MB | Size KB | Glyphs | Characters | Wrong widths | Worst area | Features |")
            print("|---|---|---|---|---|---|---|---|---|---|")
            for (font, tool, sec, mb, size, ok), p in zip(rows, pending):
                if p is None:
                    print(f"| {font} | {tool} | failed |")
                    continue
                r = p.result()
                print(f"| {font} | {tool} | {sec:.2f} | {mb:.0f} | {size / 1024:.0f} | {r['glyphs'][1]} of {r['glyphs'][0]} | {r['chars'][1]} of {r['chars'][0]} | {r['adv']} | {r['area']:.2f}% | {r['feats'][1]} of {r['feats'][0]} |")


if sys.argv[1:2] == ["--check"]:
    print(compare(*sys.argv[2:4]))
else:
    main()
