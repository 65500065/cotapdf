#!/usr/bin/env python3
"""
Reproducible PDF engine benchmark suite:
Cota PDF (`crates/motor`, pure Rust) vs PyMuPDF (MuPDF C), pypdfium2 (Chrome PDFium C++), and pypdf.

Usage:
  python benchmarks/run_benchmarks.py
  python benchmarks/run_benchmarks.py --skip-download        # synthetic CAD + 100k-page PDFs only (offline)
  python benchmarks/run_benchmarks.py --compare-x64          # on Windows ARM64, also benchmark x86_64 Cota
  python benchmarks/run_benchmarks.py --pdf-dir <dir>        # reuse already downloaded PDFs

Optional Python packages for head-to-head comparison:
  pip install pymupdf pypdfium2 pypdf
"""

import argparse
import importlib.metadata
import json
import os
import platform
import statistics
import subprocess
import sys
import time
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DEFAULT_CACHE = ROOT / "benchmarks" / ".cache"

PUBLIC_PDFS = {
    "attention": (
        "attention_arxiv.pdf",
        "https://arxiv.org/pdf/1706.03762.pdf",
    ),
    "pdf32000": (
        "PDF32000_2008.pdf",
        "https://opensource.adobe.com/dc-acrobat-sdk-docs/pdfstandards/PDF32000_2008.pdf",
    ),
}


def bench_ms(warmup: int, runs: int, fn) -> float:
    for _ in range(warmup):
        fn()
    times = []
    for _ in range(runs):
        t0 = time.perf_counter()
        fn()
        times.append((time.perf_counter() - t0) * 1e3)
    return statistics.median(times)


def download_if_missing(dest: Path, url: str) -> bool:
    if dest.is_file() and dest.stat().st_size > 1024:
        return True
    dest.parent.mkdir(parents=True, exist_ok=True)
    print(f"Downloading {dest.name} from {url} ...")
    try:
        req = urllib.request.Request(url, headers={"User-Agent": "cotapdf-bench/1.0"})
        tmp = dest.with_suffix(".tmp")
        with urllib.request.urlopen(req, timeout=60) as resp, open(tmp, "wb") as f:
            while True:
                chunk = resp.read(1 << 16)
                if not chunk:
                    break
                f.write(chunk)
        tmp.replace(dest)
        return True
    except Exception as e:
        print(f"  Warning: could not download {dest.name}: {e}")
        return False


def build_cota_bench(target: str | None = None) -> Path:
    cmd = ["cargo", "build", "--release", "-p", "motor", "--example", "bench_suite"]
    if target:
        cmd += ["--target", target]
    print(f"Building Cota PDF benchmark runner ({target or 'native'}) ...")
    subprocess.run(cmd, cwd=ROOT, check=True)
    exe_name = "bench_suite.exe" if os.name == "nt" else "bench_suite"
    if target:
        return ROOT / "target" / target / "release" / "examples" / exe_name
    return ROOT / "target" / "release" / "examples" / exe_name


def run_cota(exe: Path, files: dict[str, Path]) -> dict:
    cmd = [str(exe)]
    flag_map = {
        "attention": "--attention",
        "pdf32000": "--pdf32000",
        "cad_a0": "--cad-a0",
        "pages_100k": "--pages-100k",
    }
    for k, flag in flag_map.items():
        if k in files and files[k].is_file():
            cmd += [flag, str(files[k])]
    out = subprocess.check_output(cmd, text=True)
    return json.loads(out)


def run_mupdf(files: dict[str, Path]) -> dict | None:
    try:
        import pymupdf as fitz
    except ImportError:
        return None

    res = {}
    for name, key, runs in [
        ("open:attention_15p", "attention", 15),
        ("open:pdf32000_756p", "pdf32000", 11),
        ("open:cad_a0_300k", "cad_a0", 15),
        ("open:pages_100k", "pages_100k", 7),
    ]:
        if key not in files:
            continue
        p = str(files[key])
        pages = [0]

        def fn():
            d = fitz.open(p)
            pages[0] = d.page_count
            d.close()

        res[name] = {"ms": bench_ms(2, runs, fn), "note": f"{pages[0]} pages"}

    for name, key, runs in [
        ("jump_mid_last:pages_100k", "pages_100k", 7),
        ("jump_mid_last:pdf32000_756p", "pdf32000", 11),
    ]:
        if key not in files:
            continue
        p = str(files[key])

        def fn():
            d = fitz.open(p)
            n = d.page_count
            _ = d[n // 2].rect
            _ = d[n - 1].rect
            d.close()

        res[name] = {"ms": bench_ms(2, runs, fn), "note": "ok"}

    mat150 = fitz.Matrix(150.0 / 72.0, 150.0 / 72.0)
    for name, key, page_idx, runs in [
        ("render150_1t:attention_p1", "attention", 0, 9),
        ("render150_1t:pdf32000_p50", "pdf32000", 49, 9),
        ("render150_1t:cad_a0_300k", "cad_a0", 0, 5),
    ]:
        if key not in files:
            continue
        d = fitz.open(str(files[key]))
        dims = [0, 0]

        def fn():
            pg = d[page_idx]
            pix = pg.get_pixmap(matrix=mat150, alpha=False)
            dims[0], dims[1] = pix.width, pix.height

        res[name] = {"ms": bench_ms(1, runs, fn), "note": f"{dims[0]}x{dims[1]}"}
        d.close()

    if "cad_a0" in files:
        d = fitz.open(str(files["cad_a0"]))
        pg = d[0]
        scale = 1200.0 / 72.0
        mat1200 = fitz.Matrix(scale, scale)
        clip = fitz.Rect(12000 / scale, 8000 / scale, (12000 + 1024) / scale, (8000 + 1024) / scale)
        dl = pg.get_displaylist()
        sz = [0]

        def fn_cached():
            pix = dl.get_pixmap(matrix=mat1200, clip=clip, alpha=False)
            sz[0] = len(pix.samples)

        res["zoom1200_tile_cached:cad_a0_300k"] = {
            "ms": bench_ms(2, 11, fn_cached),
            "note": f"1024x1024 bytes={sz[0]}",
        }

        def fn_cold():
            pix = d[0].get_pixmap(matrix=mat1200, clip=clip, alpha=False)
            sz[0] = len(pix.samples)

        res["zoom1200_tile_cold:cad_a0_300k"] = {
            "ms": bench_ms(1, 5, fn_cold),
            "note": f"1024x1024 bytes={sz[0]}",
        }
        d.close()

    for name, key, runs in [
        ("text_all_1t:attention_15p", "attention", 7),
        ("text_all_1t:pdf32000_756p", "pdf32000", 3),
    ]:
        if key not in files:
            continue
        d = fitz.open(str(files[key]))
        chars = [0]

        def fn():
            c = 0
            for pg in d:
                c += len(pg.get_text("text"))
            chars[0] = c

        res[name] = {"ms": bench_ms(1, runs, fn), "note": f"{chars[0]} chars"}
        d.close()

    ver = importlib.metadata.version("PyMuPDF")
    return {"version": ver, "results": res}


def run_pdfium(files: dict[str, Path]) -> dict | None:
    try:
        import pypdfium2 as pdfium
    except ImportError:
        return None

    res = {}
    for name, key, runs in [
        ("open:attention_15p", "attention", 15),
        ("open:pdf32000_756p", "pdf32000", 11),
        ("open:cad_a0_300k", "cad_a0", 15),
        ("open:pages_100k", "pages_100k", 7),
    ]:
        if key not in files:
            continue
        p = str(files[key])
        pages = [0]

        def fn():
            d = pdfium.PdfDocument(p)
            pages[0] = len(d)
            d.close()

        res[name] = {"ms": bench_ms(2, runs, fn), "note": f"{pages[0]} pages"}

    for name, key, runs in [
        ("jump_mid_last:pages_100k", "pages_100k", 7),
        ("jump_mid_last:pdf32000_756p", "pdf32000", 11),
    ]:
        if key not in files:
            continue
        p = str(files[key])

        def fn():
            d = pdfium.PdfDocument(p)
            n = len(d)
            p1 = d[n // 2]
            _ = p1.get_size()
            p1.close()
            p2 = d[n - 1]
            _ = p2.get_size()
            p2.close()
            d.close()

        res[name] = {"ms": bench_ms(2, runs, fn), "note": "ok"}

    scale150 = 150.0 / 72.0
    for name, key, page_idx, runs in [
        ("render150_1t:attention_p1", "attention", 0, 9),
        ("render150_1t:pdf32000_p50", "pdf32000", 49, 9),
        ("render150_1t:cad_a0_300k", "cad_a0", 0, 5),
    ]:
        if key not in files:
            continue
        d = pdfium.PdfDocument(str(files[key]))
        dims = [0, 0]

        def fn():
            pg = d[page_idx]
            bm = pg.render(scale=scale150)
            dims[0], dims[1] = bm.width, bm.height
            bm.close()
            pg.close()

        res[name] = {"ms": bench_ms(1, runs, fn), "note": f"{dims[0]}x{dims[1]}"}
        d.close()

    if "cad_a0" in files:
        d = pdfium.PdfDocument(str(files["cad_a0"]))
        pg = d[0]
        pw, ph = pg.get_size()
        pg.close()
        scale = 1200.0 / 72.0
        left = 12000.0 / scale
        top = 8000.0 / scale
        right = pw - (12000.0 + 1024.0) / scale
        bottom = ph - (8000.0 + 1024.0) / scale
        dims = [0, 0]

        def fn_cold():
            p = d[0]
            bm = p.render(scale=scale, crop=(left, bottom, right, top))
            dims[0], dims[1] = bm.width, bm.height
            bm.close()
            p.close()

        res["zoom1200_tile_cold:cad_a0_300k"] = {
            "ms": bench_ms(1, 5, fn_cold),
            "note": f"{dims[0]}x{dims[1]}",
        }
        d.close()

    for name, key, runs in [
        ("text_all_1t:attention_15p", "attention", 7),
        ("text_all_1t:pdf32000_756p", "pdf32000", 3),
    ]:
        if key not in files:
            continue
        d = pdfium.PdfDocument(str(files[key]))
        n = len(d)
        chars = [0]

        def fn():
            c = 0
            for i in range(n):
                p = d[i]
                tp = p.get_textpage()
                c += len(tp.get_text_range())
                tp.close()
                p.close()
            chars[0] = c

        res[name] = {"ms": bench_ms(1, runs, fn), "note": f"{chars[0]} chars"}
        d.close()

    ver = importlib.metadata.version("pypdfium2")
    return {"version": ver, "results": res}


def run_pypdf(files: dict[str, Path]) -> dict | None:
    try:
        import pypdf
    except ImportError:
        return None

    res = {}
    for name, key, runs in [
        ("open:attention_15p", "attention", 11),
        ("open:pdf32000_756p", "pdf32000", 5),
        ("open:cad_a0_300k", "cad_a0", 11),
        ("open:pages_100k", "pages_100k", 3),
    ]:
        if key not in files:
            continue
        p = str(files[key])
        pages = [0]

        def fn():
            r = pypdf.PdfReader(p)
            pages[0] = len(r.pages)

        try:
            res[name] = {"ms": bench_ms(1, runs, fn), "note": f"{pages[0]} pages"}
        except Exception as e:
            res[name] = {"ms": None, "note": f"error: {type(e).__name__}"}

    if "attention" in files:
        r = pypdf.PdfReader(str(files["attention"]))
        chars = [0]

        def fn():
            c = 0
            for pg in r.pages:
                c += len(pg.extract_text() or "")
            chars[0] = c

        res["text_all_1t:attention_15p"] = {"ms": bench_ms(1, 5, fn), "note": f"{chars[0]} chars"}

    ver = importlib.metadata.version("pypdf")
    return {"version": ver, "results": res}


def fmt(entry: dict | None) -> str:
    if not entry:
        return "-"
    ms = entry.get("ms")
    if ms is None:
        return entry.get("note", "err")
    if ms < 10.0:
        return f"{ms:.2f} ms"
    if ms < 100.0:
        return f"{ms:.1f} ms"
    return f"{ms:,.0f} ms"


def main():
    ap = argparse.ArgumentParser(description="Reproducible Cota PDF engine benchmarks")
    ap.add_argument("--cache-dir", type=Path, default=DEFAULT_CACHE)
    ap.add_argument("--pdf-dir", type=Path, default=None, help="Optional folder with pre-downloaded PDFs")
    ap.add_argument("--skip-download", action="store_true", help="Do not download public PDFs (offline synthetic only)")
    ap.add_argument("--compare-x64", action="store_true", help="Also build and run x86_64 Cota binary (for ARM64 Windows)")
    ap.add_argument("--out", type=Path, default=None, help="Write JSON results to this file")
    args = ap.parse_args()

    cache = args.cache_dir
    cache.mkdir(parents=True, exist_ok=True)

    exe_native = build_cota_bench(None)
    # Generate deterministic synthetic CAD (300k strokes) + 100k-page PDFs locally.
    subprocess.run([str(exe_native), "--generate", str(cache)], check=True)

    files: dict[str, Path] = {
        "cad_a0": cache / "cad_a0_300k.pdf",
        "pages_100k": cache / "pages_100k.pdf",
    }

    for key, (fname, url) in PUBLIC_PDFS.items():
        if args.pdf_dir and (args.pdf_dir / fname).is_file():
            files[key] = args.pdf_dir / fname
        else:
            dest = cache / fname
            if dest.is_file() or (not args.skip_download and download_if_missing(dest, url)):
                files[key] = dest

    print("\nRunning Cota PDF (native) ...")
    cota_native = run_cota(exe_native, files)

    cota_x64 = None
    if args.compare_x64:
        exe_x64 = build_cota_bench("x86_64-pc-windows-msvc")
        print("Running Cota PDF (x86_64, same ISA as x64 wheels) ...")
        cota_x64 = run_cota(exe_x64, files)

    print("Running PyMuPDF (if installed) ...")
    mupdf = run_mupdf(files)
    if mupdf is None:
        print("  Skipped (install with: pip install pymupdf)")

    print("Running pypdfium2 (if installed) ...")
    pdfium = run_pdfium(files)
    if pdfium is None:
        print("  Skipped (install with: pip install pypdfium2)")

    print("Running pypdf (if installed) ...")
    pypdf_res = run_pypdf(files)
    if pypdf_res is None:
        print("  Skipped (install with: pip install pypdf)")

    payload = {
        "platform": platform.platform(),
        "machine": platform.machine(),
        "python": sys.version.split()[0],
        "python_arch": platform.architecture()[0],
        "cota_native": cota_native,
        "cota_x64": cota_x64,
        "mupdf": mupdf,
        "pdfium": pdfium,
        "pypdf": pypdf_res,
    }

    out_path = args.out or (cache / "results.json")
    out_path.write_text(json.dumps(payload, indent=2), encoding="utf-8")

    # Print clean summary table.
    print("\n" + "=" * 96)
    print(f"Hardware: {platform.platform()} ({platform.machine()}) | Cota native: {cota_native['arch']} ({cota_native['threads']}T)")
    if mupdf:
        print(f"PyMuPDF: {mupdf['version']}", end="  ")
    if pdfium:
        print(f"pypdfium2: {pdfium['version']}", end="  ")
    if pypdf_res:
        print(f"pypdf: {pypdf_res['version']}", end="")
    print("\n" + "=" * 96)

    cols = ["Benchmark", f"Cota ({cota_native['arch']})"]
    if cota_x64:
        cols.append("Cota (x86_64)")
    if mupdf:
        cols.append("MuPDF")
    if pdfium:
        cols.append("PDFium")
    if pypdf_res:
        cols.append("pypdf")

    rows_order = [
        ("open:attention_15p", "Open attention_arxiv.pdf (15p)"),
        ("open:pdf32000_756p", "Open PDF32000_2008.pdf (756p, 22.5 MB)"),
        ("open:cad_a0_300k", "Open cad_a0_300k.pdf (A0, 300k strokes)"),
        ("open:pages_100k", "Open pages_100k.pdf (100,000 pages)"),
        ("jump_mid_last:pages_100k", "Open + jump p.50,000 & p.100,000"),
        ("jump_mid_last:pdf32000_756p", "Open + jump p.378 & p.756 (PDF32000)"),
        ("render150_1t:cad_a0_300k", "Render A0 CAD 300k @ 150 DPI (1T)"),
        ("render150_mt:cad_a0_300k", "Render A0 CAD 300k @ 150 DPI (MT)"),
        ("zoom1200_tile_cold:cad_a0_300k", "Zoom 1200 DPI 1024x1024 tile (cold)"),
        ("zoom1200_tile_cached:cad_a0_300k", "Zoom 1200 DPI 1024x1024 tile (cached DL)"),
        ("text_all_1t:attention_15p", "Text extract attention_arxiv 15p (1T)"),
        ("text_all_mt:attention_15p", "Text extract attention_arxiv 15p (MT)"),
        ("text_all_1t:pdf32000_756p", "Text extract PDF32000 756p (1T)"),
        ("text_all_mt:pdf32000_756p", "Text extract PDF32000 756p (MT)"),
        ("render150_1t:attention_p1", "Render attention p.1 @ 150 DPI (1T)"),
        ("render150_mt:attention_p1", "Render attention p.1 @ 150 DPI (MT)"),
        ("render150_1t:pdf32000_p50", "Render PDF32000 p.50 @ 150 DPI (1T)"),
        ("render150_mt:pdf32000_p50", "Render PDF32000 p.50 @ 150 DPI (MT)"),
    ]

    print("| " + " | ".join(cols) + " |")
    print("| " + " | ".join(["---"] + ["---:"] * (len(cols) - 1)) + " |")
    for key, label in rows_order:
        cn = cota_native["results"].get(key)
        if not cn:
            continue
        row = [label, fmt(cn)]
        if cota_x64:
            row.append(fmt(cota_x64["results"].get(key)))
        if mupdf:
            row.append(fmt(mupdf["results"].get(key)))
        if pdfium:
            row.append(fmt(pdfium["results"].get(key)))
        if pypdf_res:
            row.append(fmt(pypdf_res["results"].get(key)))
        print("| " + " | ".join(row) + " |")

    print(f"\nSaved raw results to {out_path}")


if __name__ == "__main__":
    main()
