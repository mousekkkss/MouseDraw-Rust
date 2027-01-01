//! Compare the indexed data, not deflate output or PNG chunk boundaries.
//! One shared 16-bit page keeps source storage constant across all cases.
use super::*;
use crate::palette::bounded::PASSES;
use std::collections::BTreeSet;

fn swatch(slot: usize, colors: usize) -> [u8; 4] {
    let r = slot as u8;
    let g = (slot >> 8) as u8;
    if colors > 258 {
        // A many-colour control for the sampled and dithered hot path.
        [r.wrapping_mul(197), g.wrapping_mul(13), r.rotate_left(3) ^ g, 255 - (r & 127)]
    } else {
        // Eight distinct RGBA inputs share each reduced lookup code. Some
        // also share RGB, and differ only in nonzero alpha.
        [r & !1, (r & 248) | g, !(r & !1), 200 + (r & 7)]
    }
}

fn sheet([w, h]: Coord, colors: usize) -> Document {
    let mut doc = Document::new(w, h, Depth::Sixteen).unwrap();
    doc.paper = None;
    let mut seen = BTreeSet::new();
    let pixels = (0..PIXELS).map(|i| {
        let mut c = swatch(i % colors, colors);
        if i % 29 == 0 { c[3] = 0; } else { seen.insert(c); }
        rgba16(c)
    }).collect();
    assert_eq!(seen.len(), colors);
    let tile = Arc::new(Tile::from_pixels(pixels).unwrap());
    let layer = doc.active_mut();
    for y in 0..h.div_ceil(EDGE) {
        for x in 0..w.div_ceil(EDGE) {
            layer.pixels.set([x, y], Some(tile.clone()));
        }
    }
    doc.validate().unwrap();
    doc
}

// Independent scalar reference for exact and undithered sampled inputs.
// Use the same palette as the writer but no production mapping or key code.
fn reference(src: &[[u8; 4]], palette: &[[u8; 4]], sampled: bool) -> Vec<u8> {
    let first = usize::from(src.iter().any(|c| c[3] == 0));
    let mut buckets = BTreeMap::new();
    src.iter().map(|p| {
        if p[3] == 0 { return 0; }
        let nearest = || {
            let mut best = (u32::MAX, 0);
            for (i, c) in palette.iter().enumerate().skip(first) {
                let distance = (0..4).map(|k| u32::from(c[k].abs_diff(p[k])).pow(2)).sum::<u32>();
                best = best.min((distance, i));
            }
            best.1 as u8
        };
        if !sampled { return nearest(); }
        let code = [p[0] / 8, p[1] / 8, p[2] / 8, p[3] / 32];
        *buckets.entry(code).or_insert_with(nearest)
    }).collect()
}

#[test]
fn exact_lookup_collision_transparency_reduction_and_threshold_use_the_same_nearest_index() {
    let ctx = Context::standalone();
    for n in [1, 8, 128, 255, 256, 257, 258] {
        for clear in [false, true] {
            // The final 257th colour alone stays exact. A subsequent
            // transparent pixel must not activate sampled mapping either.
            let mut src: Vec<_> = (0..n).map(|i| swatch(i, n)).collect();
            if clear { src.push([199, 84, 26, 0]); }
            for repeat in [false, true] {
                if repeat { src.extend_from_within(..); }
                let sampled = n > 257 || (n == 257 && repeat);
                let (palette, indices) = quantize(&src, 17, false, &ctx).unwrap();
                assert_eq!(indices, reference(&src, &palette, sampled));
                if !sampled {
                    assert_eq!(quantize(&src, 17, true, &ctx).unwrap(), (palette, indices));
                }
            }
        }
    }
}

#[test]
#[ignore = "one synthetic 4K indexed PNG per process, including durable publication"]
fn few_color_profile() {
    let colors: usize = std::env::var("MD_INDEX_COLORS").unwrap().parse().unwrap();
    let mib: usize = std::env::var("MD_INDEX_MIB").unwrap().parse().unwrap();
    assert!(matches!(colors, 1 | 8 | 32 | 128 | 255 | 256 | 257 | 258 | 4096));
    let expected_mode = match mib {
        32 => 2, 80 => 1, 128 => 0, _ => panic!("unknown MD_INDEX_MIB"),
    };
    let size = [4096, 3072];
    let doc = sheet(size, colors);
    let settings = Settings { indexed: true, dither: true, ..Default::default() };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("swatches.png");
    let ctx = Context::standalone();
    PASSES.with(|p| p.set(0));
    let initial = memory().0;
    let start = Instant::now();
    let report = crate::write_file(&path, &doc, &settings, mib << 20, &ctx).unwrap();
    let ns = start.elapsed().as_nanos() as u64;
    let (rss, peak) = memory();
    let mode = PASSES.with(std::cell::Cell::get);
    assert_eq!(mode, expected_mode);
    assert_eq!(report.count, 1);
    let bytes = std::fs::metadata(&path).unwrap().len();
    assert!(bytes > 0);
    assert_eq!(bytes, report.bytes);
    let [_, indices, palette, alpha] = inspect(&path, size, bytes);
    println!("\nindex_exact_profile {}", serde_json::json!({
        "colors": colors, "budget_mib": mib, "arch": std::env::consts::ARCH,
        "size": size, "layers": 1, "dither": true, "status": "ok", "mode": mode,
        "elapsed_ns": ns, "initial_kib": initial, "rss_kib": rss, "peak_kib": peak,
        "bytes": bytes, "indices": indices, "palette": palette, "alpha": alpha,
    }));
}
