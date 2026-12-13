//! Reproducible benchmark suite for `motor` (Cota PDF's pure-Rust PDF engine).
//!
//! Usage:
//!   cargo run --release -p motor --example bench_suite -- --generate benchmarks/.cache
//!   cargo run --release -p motor --example bench_suite -- \
//!       --attention <path> --pdf32000 <path> --cad-a0 <path> --pages-100k <path>
//!
//! Outputs clean JSON with in-process median timings (milliseconds, warm OS cache,
//! no process startup overhead or PNG encoding).

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Instant;

use flate2::write::ZlibEncoder;
use flate2::Compression;
use motor::render::{build_display_list, extract_text, render_page_parallel, render_tile};
use motor::Document;

fn median_ms(warmup: usize, runs: usize, mut f: impl FnMut()) -> f64 {
    for _ in 0..warmup {
        f();
    }
    let mut times = Vec::with_capacity(runs);
    for _ in 0..runs {
        let t0 = Instant::now();
        f();
        times.push(t0.elapsed().as_secs_f64() * 1e3);
    }
    times.sort_by(|a, b| a.total_cmp(b));
    let mid = times.len() / 2;
    if times.len() % 2 == 1 {
        times[mid]
    } else {
        (times[mid - 1] + times[mid]) * 0.5
    }
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            _ => out.push(c),
        }
    }
    out
}

/// Generates a deterministic 300,000-stroke A0 architectural CAD stress PDF (~5 MB).
fn generate_cad_a0_300k(path: &Path) -> std::io::Result<()> {
    // A0 landscape in PDF points (1189 x 841 mm = 3370 x 2384 pt).
    let (w, h) = (3370.0f64, 2384.0f64);
    let mut raw = Vec::with_capacity(8 * 1024 * 1024);
    raw.extend_from_slice(b"0.35 w 0.12 0.16 0.22 RG\n");

    let mut strokes = 0usize;
    // 1. Dense architectural grid + bays (150,000 short line segments).
    let cols = 500usize;
    let rows = 300usize;
    let dx = (w - 160.0) / cols as f64;
    let dy = (h - 160.0) / rows as f64;
    for r in 0..rows {
        let y = 80.0 + r as f64 * dy;
        for c in 0..cols {
            let x = 80.0 + c as f64 * dx;
            let x2 = x + dx * 0.82;
            let y2 = y + if (r + c) % 2 == 0 { dy * 0.82 } else { 0.0 };
            let _ = writeln!(raw, "{x:.1} {y:.1} m {x2:.1} {y2:.1} l S");
            strokes += 1;
        }
    }

    // 2. Diagonal structural hatching & trusses (150,000 segments in color layers).
    raw.extend_from_slice(b"0.25 w 0.10 0.35 0.65 RG\n");
    let mut seed: u64 = 0x5EED_C07A_2026_0001;
    let mut next_f = || -> f64 {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((seed >> 11) as f64) / ((1u64 << 53) as f64)
    };
    while strokes < 300_000 {
        let x0 = 90.0 + next_f() * (w - 180.0);
        let y0 = 90.0 + next_f() * (h - 180.0);
        let len = 8.0 + next_f() * 55.0;
        let ang = ((strokes % 8) as f64) * std::f64::consts::FRAC_PI_4;
        let x1 = (x0 + len * ang.cos()).clamp(60.0, w - 60.0);
        let y1 = (y0 + len * ang.sin()).clamp(60.0, h - 60.0);
        let _ = writeln!(raw, "{x0:.1} {y0:.1} m {x1:.1} {y1:.1} l S");
        strokes += 1;
    }

    // Border & title block
    raw.extend_from_slice(b"1.5 w 0 0 0 RG 40 40 3290 2304 re S\n");
    raw.extend_from_slice(b"BT /F1 28 Tf 2680 95 Td (COTA CAD BENCHMARK A0 - 300,000 STROKES) Tj ET\n");

    let mut enc = ZlibEncoder::new(Vec::new(), Compression::fast());
    enc.write_all(&raw)?;
    let compressed = enc.finish()?;

    let mut out = BufWriter::new(File::create(path)?);
    let mut offs = vec![0usize];
    let mut pos = 0usize;
    let emit = |buf: &[u8], out: &mut BufWriter<File>, pos: &mut usize| -> std::io::Result<()> {
        out.write_all(buf)?;
        *pos += buf.len();
        Ok(())
    };

    emit(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n", &mut out, &mut pos)?;

    // 1: Catalog
    offs.push(pos);
    emit(b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n", &mut out, &mut pos)?;
    // 2: Pages
    offs.push(pos);
    emit(b"2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n", &mut out, &mut pos)?;
    // 3: Page
    offs.push(pos);
    emit(
        b"3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 3370 2384] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>\nendobj\n",
        &mut out,
        &mut pos,
    )?;
    // 4: Font
    offs.push(pos);
    emit(b"4 0 obj\n<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>\nendobj\n", &mut out, &mut pos)?;
    // 5: Compressed content stream
    offs.push(pos);
    let hdr = format!("5 0 obj\n<< /Length {} /Filter /FlateDecode >>\nstream\n", compressed.len());
    emit(hdr.as_bytes(), &mut out, &mut pos)?;
    emit(&compressed, &mut out, &mut pos)?;
    emit(b"\nendstream\nendobj\n", &mut out, &mut pos)?;

    let xref_pos = pos;
    let xhdr = format!("xref\n0 {}\n0000000000 65535 f \n", offs.len());
    emit(xhdr.as_bytes(), &mut out, &mut pos)?;
    for &o in &offs[1..] {
        let line = format!("{o:010} 00000 n \n");
        emit(line.as_bytes(), &mut out, &mut pos)?;
    }
    let tr = format!(
        "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref_pos}\n%%EOF\n",
        offs.len()
    );
    emit(tr.as_bytes(), &mut out, &mut pos)?;
    out.flush()
}

/// Generates a valid 100,000-page PDF with a balanced /Pages tree (radix 64).
fn generate_pages_100k(path: &Path) -> std::io::Result<()> {
    const TOTAL_PAGES: usize = 100_000;
    const FANOUT: usize = 64;

    // Build tree levels bottom-up.
    // Obj 1: Catalog
    // Obj 2: Shared Helvetica font
    // Obj 3: Shared content stream
    // Obj 4..=4+TOTAL_PAGES-1: Leaf /Page objects
    // Then internal /Pages nodes up to root.
    let first_page_id = 4usize;
    let mut levels: Vec<Vec<(usize, usize, Vec<usize>)>> = Vec::new();
    // Level 0: page leaf IDs (count=1)
    let mut prev_nodes: Vec<(usize, usize)> = (0..TOTAL_PAGES).map(|i| (first_page_id + i, 1)).collect();
    let mut next_id = first_page_id + TOTAL_PAGES;
    let mut parent_of: Vec<usize> = vec![0; next_id + 4000];

    while prev_nodes.len() > 1 {
        let mut cur_level = Vec::new();
        let mut next_prev = Vec::new();
        for chunk in prev_nodes.chunks(FANOUT) {
            let id = next_id;
            next_id += 1;
            if parent_of.len() <= id {
                parent_of.resize(id + 1024, 0);
            }
            let count: usize = chunk.iter().map(|&(_, c)| c).sum();
            let kids: Vec<usize> = chunk.iter().map(|&(k, _)| k).collect();
            for &k in &kids {
                parent_of[k] = id;
            }
            cur_level.push((id, count, kids));
            next_prev.push((id, count));
        }
        levels.push(cur_level);
        prev_nodes = next_prev;
    }
    let root_pages_id = prev_nodes[0].0;

    let mut out = BufWriter::with_capacity(1 << 20, File::create(path)?);
    let mut offs = vec![0usize; next_id];
    let mut pos = 0usize;

    let head = b"%PDF-1.4\n";
    out.write_all(head)?;
    pos += head.len();

    // 1: Catalog
    offs[1] = pos;
    let cat = format!("1 0 obj\n<< /Type /Catalog /Pages {root_pages_id} 0 R >>\nendobj\n");
    out.write_all(cat.as_bytes())?;
    pos += cat.len();

    // 2: Font
    offs[2] = pos;
    let font = b"2 0 obj\n<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>\nendobj\n";
    out.write_all(font)?;
    pos += font.len();

    // 3: Shared content stream
    offs[3] = pos;
    let stream = b"BT /F1 14 Tf 72 740 Td (Cota PDF 100,000-page benchmark document) Tj ET";
    let cobj = format!(
        "3 0 obj\n<< /Length {} >>\nstream\n{}\nendstream\nendobj\n",
        stream.len(),
        std::str::from_utf8(stream).unwrap()
    );
    out.write_all(cobj.as_bytes())?;
    pos += cobj.len();

    // Leaf /Page objects
    let mut buf = String::with_capacity(160);
    for i in 0..TOTAL_PAGES {
        let id = first_page_id + i;
        let par = parent_of[id];
        offs[id] = pos;
        buf.clear();
        use std::fmt::Write as _;
        let _ = write!(
            buf,
            "{id} 0 obj\n<< /Type /Page /Parent {par} 0 R /MediaBox [0 0 595 842] /Resources << /Font << /F1 2 0 R >> >> /Contents 3 0 R >>\nendobj\n"
        );
        out.write_all(buf.as_bytes())?;
        pos += buf.len();
    }

    // Internal /Pages nodes
    for level in &levels {
        for (id, count, kids) in level {
            offs[*id] = pos;
            buf.clear();
            use std::fmt::Write as _;
            let _ = write!(buf, "{id} 0 obj\n<< /Type /Pages ");
            if parent_of[*id] != 0 {
                let _ = write!(buf, "/Parent {} 0 R ", parent_of[*id]);
            }
            let _ = write!(buf, "/Count {count} /Kids [");
            for &k in kids {
                let _ = write!(buf, "{k} 0 R ");
            }
            buf.push_str("] >>\nendobj\n");
            out.write_all(buf.as_bytes())?;
            pos += buf.len();
        }
    }

    let xref_pos = pos;
    let xhdr = format!("xref\n0 {next_id}\n0000000000 65535 f \n");
    out.write_all(xhdr.as_bytes())?;
    for &o in &offs[1..next_id] {
        let line = format!("{o:010} 00000 n \n");
        out.write_all(line.as_bytes())?;
    }
    let tr = format!("trailer\n<< /Size {next_id} /Root 1 0 R >>\nstartxref\n{xref_pos}\n%%EOF\n");
    out.write_all(tr.as_bytes())?;
    out.flush()
}

fn extract_all_text(doc: &Arc<Document>, threads: usize) -> usize {
    let n = doc.page_count();
    if threads <= 1 || n <= 1 {
        let mut total = 0usize;
        for i in 0..n {
            if let Ok(pg) = doc.page(i) {
                if let Ok(tp) = extract_text(doc, &pg) {
                    total += tp.text().chars().count();
                }
            }
        }
        return total;
    }
    let next = Arc::new(AtomicUsize::new(0));
    let total = Arc::new(AtomicUsize::new(0));
    let t = threads.min(n);
    std::thread::scope(|s| {
        for _ in 0..t {
            let doc = doc.clone();
            let next = next.clone();
            let total = total.clone();
            s.spawn(move || {
                let mut local = 0usize;
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    if i >= n {
                        break;
                    }
                    if let Ok(pg) = doc.page(i) {
                        if let Ok(tp) = extract_text(&doc, &pg) {
                            local += tp.text().chars().count();
                        }
                    }
                }
                total.fetch_add(local, Ordering::Relaxed);
            });
        }
    });
    total.load(Ordering::Relaxed)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(|s| s.as_str()) == Some("--generate") {
        let dir = PathBuf::from(args.get(1).expect("usage: bench_suite --generate <dir>"));
        std::fs::create_dir_all(&dir).expect("create output dir");
        let cad = dir.join("cad_a0_300k.pdf");
        if !cad.is_file() {
            eprintln!("Generating {}...", cad.display());
            generate_cad_a0_300k(&cad).expect("generate cad_a0_300k.pdf");
        }
        let p100k = dir.join("pages_100k.pdf");
        if !p100k.is_file() {
            eprintln!("Generating {}...", p100k.display());
            generate_pages_100k(&p100k).expect("generate pages_100k.pdf");
        }
        return;
    }

    let mut attention: Option<PathBuf> = None;
    let mut pdf32000: Option<PathBuf> = None;
    let mut cad_a0: Option<PathBuf> = None;
    let mut pages_100k: Option<PathBuf> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--attention" => {
                attention = args.get(i + 1).map(PathBuf::from);
                i += 2;
            }
            "--pdf32000" => {
                pdf32000 = args.get(i + 1).map(PathBuf::from);
                i += 2;
            }
            "--cad-a0" => {
                cad_a0 = args.get(i + 1).map(PathBuf::from);
                i += 2;
            }
            "--pages-100k" => {
                pages_100k = args.get(i + 1).map(PathBuf::from);
                i += 2;
            }
            _ => i += 1,
        }
    }

    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
    let mut entries: Vec<(String, f64, String)> = Vec::new();
    let mut push = |name: &str, ms: f64, note: String| {
        entries.push((name.to_string(), ms, note));
    };

    // 1. Open + page count
    for (name, opt, runs) in [
        ("open:attention_15p", &attention, 15usize),
        ("open:pdf32000_756p", &pdf32000, 11),
        ("open:cad_a0_300k", &cad_a0, 15),
        ("open:pages_100k", &pages_100k, 7),
    ] {
        if let Some(p) = opt.as_ref().filter(|p| p.is_file()) {
            let mut count = 0usize;
            let ms = median_ms(2, runs, || {
                let d = Document::open(p).expect("open");
                count = d.page_count();
            });
            push(name, ms, format!("{count} pages"));
        }
    }

    // 2. Open + jump mid & last page
    for (name, opt, runs) in [
        ("jump_mid_last:pages_100k", &pages_100k, 7usize),
        ("jump_mid_last:pdf32000_756p", &pdf32000, 11),
    ] {
        if let Some(p) = opt.as_ref().filter(|p| p.is_file()) {
            let ms = median_ms(2, runs, || {
                let d = Document::open(p).expect("open");
                let n = d.page_count();
                let _ = d.page(n / 2).expect("mid").size();
                let _ = d.page(n - 1).expect("last").size();
            });
            push(name, ms, "ok".into());
        }
    }

    // 3. Full page render @ 150 DPI (1T and MT)
    let zoom150 = 150.0 / 72.0;
    for (base, opt, page_idx, runs) in [
        ("attention_p1", &attention, 0usize, 9usize),
        ("pdf32000_p50", &pdf32000, 49, 9),
        ("cad_a0_300k", &cad_a0, 0, 5),
    ] {
        if let Some(p) = opt.as_ref().filter(|p| p.is_file()) {
            let d = Document::open(p).expect("open");
            let mut dims = (0u32, 0u32);
            let ms_1t = median_ms(1, runs, || {
                let pg = d.page(page_idx).expect("page");
                let list = build_display_list(&d, &pg).expect("dl");
                let pix = render_page_parallel(&list, &pg, zoom150, 256, 1);
                dims = (pix.width, pix.height);
            });
            push(&format!("render150_1t:{base}"), ms_1t, format!("{}x{}", dims.0, dims.1));

            let ms_mt = median_ms(1, runs, || {
                let pg = d.page(page_idx).expect("page");
                let list = build_display_list(&d, &pg).expect("dl");
                let pix = render_page_parallel(&list, &pg, zoom150, 256, threads);
                dims = (pix.width, pix.height);
            });
            push(
                &format!("render150_mt:{base}"),
                ms_mt,
                format!("{}x{} ({threads}T)", dims.0, dims.1),
            );
        }
    }

    // 4. 1200 DPI zoomed 1024x1024 tile on A0 CAD (cached DisplayList & cold)
    if let Some(p) = cad_a0.as_ref().filter(|p| p.is_file()) {
        let d = Document::open(p).expect("open");
        let pg = d.page(0).expect("page 0");
        let zoom1200 = 1200.0 / 72.0;
        let list = build_display_list(&d, &pg).expect("dl");
        let mut bytes = 0usize;
        let ms_cached = median_ms(2, 11, || {
            let pix = render_tile(&list, &pg, zoom1200, 12000, 8000, 1024, 1024);
            bytes = pix.data.len();
        });
        push("zoom1200_tile_cached:cad_a0_300k", ms_cached, format!("1024x1024 bytes={bytes}"));

        let ms_cold = median_ms(1, 5, || {
            let pg = d.page(0).expect("page 0");
            let list = build_display_list(&d, &pg).expect("dl");
            let pix = render_tile(&list, &pg, zoom1200, 12000, 8000, 1024, 1024);
            bytes = pix.data.len();
        });
        push("zoom1200_tile_cold:cad_a0_300k", ms_cold, format!("1024x1024 bytes={bytes}"));
    }

    // 5. Full-document text extraction (1T and MT)
    for (base, opt, runs) in [
        ("attention_15p", &attention, 7usize),
        ("pdf32000_756p", &pdf32000, 3),
    ] {
        if let Some(p) = opt.as_ref().filter(|p| p.is_file()) {
            let d = Arc::new(Document::open(p).expect("open"));
            let mut chars = 0usize;
            let ms_1t = median_ms(1, runs, || {
                chars = extract_all_text(&d, 1);
            });
            push(&format!("text_all_1t:{base}"), ms_1t, format!("{chars} chars"));

            let ms_mt = median_ms(1, runs, || {
                chars = extract_all_text(&d, threads);
            });
            push(&format!("text_all_mt:{base}"), ms_mt, format!("{chars} chars ({threads}T)"));
        }
    }

    // Print clean JSON without serde dependency.
    println!("{{");
    println!("  \"arch\": \"{}\",", std::env::consts::ARCH);
    println!("  \"os\": \"{}\",", std::env::consts::OS);
    println!("  \"threads\": {threads},");
    println!("  \"results\": {{");
    for (idx, (k, ms, note)) in entries.iter().enumerate() {
        let comma = if idx + 1 < entries.len() { "," } else { "" };
        println!(
            "    \"{}\": {{ \"ms\": {:.3}, \"note\": \"{}\" }}{comma}",
            json_escape(k),
            ms,
            json_escape(note)
        );
    }
    println!("  }}");
    println!("}}");
}
