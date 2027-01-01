//! Reusable before/after fixture. The only probe is a test-only counter at
//! the source row boundary. No benchmark choices depend on the row cache.
use super::*;
use mousedraw_canvas::{Layer, PIXELS, Tile};
use std::{cell::Cell, io::Cursor, sync::Arc, time::Instant};

const CAP: usize = 32 << 20;
thread_local! { static READS: Cell<usize> = const { Cell::new(0) }; }

pub(super) fn read_row() {
    READS.with(|n| n.set(n.get() + 1));
}

// A populated base and sparse, masked layers share immutable synthetic
// pages. Fixture memory stays small even at 8K. Include hidden colour, low
// bits, fractional coverage and directional patterns across tile seams.
fn scene([w, h]: Coord, layers: u32, depth: Depth) -> Document {
    let mut doc = Document::new(w, h, depth).unwrap();
    doc.paper = None;
    let pages: Vec<_> = (0..4u16).map(|seed| {
        let data = (0..PIXELS).map(|i| {
            let x = (i as u16).wrapping_mul(2053).wrapping_add(seed * 443);
            let a = if i % 17 == 0 { 0 } else { x.rotate_left(3) };
            let p = [!x, x.rotate_left(7), x.rotate_left(10), a];
            if depth == Depth::Eight { mousedraw_canvas::rgba16(rgba8(p)) } else { p }
        }).collect();
        Arc::new(Tile::from_pixels(data).unwrap())
    }).collect();
    for i in 0..layers {
        if i > 0 { doc.layers.push(Layer::empty(u64::from(i + 1), "overlay")); }
        let layer = doc.layers.last_mut().unwrap();
        if i > 0 {
            layer.opacity = 51909;
            layer.blend = if i % 3 == 0 { Blend::Multiply } else { Blend::Normal };
            layer.clip = i % 5 == 0;
            layer.mask_enabled = true;
            layer.mask_default = 48763;
            layer.mask = Some(Tiles::default());
        }
        for y in 0..h.div_ceil(EDGE) {
            for x in 0..w.div_ceil(EDGE) {
                if i > 0 && (x * 7 + y * 3 + i * 11) % (layers * 2 + 1) != 0 { continue; }
                let k = (x + y * 3 + i) as usize % pages.len();
                layer.pixels.set([x, y], Some(pages[k].clone()));
                if let Some(mask) = &mut layer.mask {
                    mask.set([x, y], Some(pages[(k + 1) % pages.len()].clone()));
                }
            }
        }
    }
    doc.validate().unwrap();
    doc
}

// Schedule-independent oracle. Start each destination line from zero and
// evaluate all of its source lines in order. Never reuse a horizontal row.
fn reference(doc: &Document, s: &Settings, ctx: &Context) -> Vec<Color> {
    let doc = subject(doc, s).unwrap();
    let raw = original(&doc);
    let crop = region(&doc, s, ctx).unwrap();
    let image = s.image.unwrap_or(crop.size());
    let [w, h] = s.canvas.unwrap_or(image);
    let ax = Axis::new(crop.w, image[0], w, s.sampler);
    let ay = Axis::new(crop.h, image[1], h, s.sampler);
    let mut input = vec![[0; 4]; crop.w as usize];
    let mut line = vec![[0.; 4]; w as usize];
    let mut sum = line.clone();
    let mut expected = Vec::new();
    for y in 0..h {
        if image == crop.size() && image == [w, h] {
            source(&doc, raw, crop.x, crop.y.saturating_add(y as i32), &mut input);
            expected.extend_from_slice(&input);
            continue;
        }
        sum.fill([0.; 4]);
        let (first, weights) = ay.span(y as usize);
        for (i, &weight) in weights.iter().enumerate() {
            if weight == 0. { continue; }
            source(&doc, raw, crop.x, crop.y.saturating_add((first + i) as i32), &mut input);
            horizontal(&input, &ax, &mut line);
            for (p, v) in sum.iter_mut().zip(&line) {
                for c in 0..4 { p[c] += v[c] * weight; }
            }
        }
        expected.extend(sum.iter().copied().map(quantize));
    }
    // Run the common ICC/white-matte stage on already filtered pixels.
    // This second render is always direct and cannot hit a scaling path.
    if s.convert_srgb || !s.alpha || s.format == Format::Jpeg {
        let mut flat = Document::new(w, h, Depth::Sixteen).unwrap();
        flat.paper = None;
        flat.assets = doc.assets.clone();
        flat.active_mut().pixels.blit([0, 0], [w, h], &expected, w);
        let opts = Settings { convert_srgb: s.convert_srgb, alpha: s.alpha,
            format: s.format, ..Default::default() };
        expected.clear();
        rows(&flat, &opts, CAP, ctx, |_, row| {
            expected.extend_from_slice(row);
            Ok(())
        }).unwrap();
    }
    expected
}

fn compare(doc: &Document, s: Settings) {
    let ctx = Context::standalone();
    let [w, h] = dimensions(doc, &s, &ctx).unwrap();
    let expected = reference(doc, &s, &ctx);
    let mut next = 0;
    rows(doc, &s, CAP, &ctx, |y, row| {
        assert_eq!(y, next);
        next += 1;
        let at = (y * w) as usize;
        assert_eq!(row, &expected[at..at + w as usize], "row {y} of {s:?}");
        Ok(())
    }).unwrap();
    assert_eq!(next, h);
    assert_eq!(expected.len(), (w * h) as usize);
    if s.format == Format::Png {
        let mut file = Cursor::new(Vec::new());
        crate::write(&mut file, doc, &s, CAP, &ctx).unwrap();
        let image = image::load_from_memory(file.get_ref()).unwrap();
        assert_eq!([image.width(), image.height()], [w, h]);
        if s.bits(doc) == 16 {
            assert_eq!(image.to_rgba16().into_raw(), expected.as_flattened());
        } else {
            let bytes: Vec<_> = expected.into_iter().flat_map(rgba8).collect();
            assert_eq!(image.to_rgba8().into_raw(), bytes);
        }
    }
}

#[test]
fn scaled_words_match_ordered_rows_including_clipped_support_and_padding() {
    use mousedraw_filters::icc::{Kind, Profile};
    for depth in [Depth::Eight, Depth::Sixteen] {
        let mut doc = scene([137, 257], 6, depth);
        doc.assets.insert(interchange::ICC_KEY.into(), Profile::builtin(Kind::P3).bytes().unwrap());
        for sampler in Sampler::ALL {
            compare(&doc, Settings { sampler, image: Some([23, 13]), canvas: Some([18, 19]),
                area: Some([-3, -11, 147, 273]), ..Default::default() });
            compare(&doc, Settings { sampler, image: Some([31, 29]), canvas: Some([36, 22]),
                source: Source::Layer(1), trim: true, ..Default::default() });
        }
        for (image, canvas) in [
            ([1, 1], [1, 1]), ([6, 2], [7, 9]), ([8, 5], [5, 1]),
            ([29, 64], [29, 64]), ([13, 120], [15, 119]),
            ([44, 258], [46, 259]), ([202, 17], [201, 18]),
        ] {
            compare(&doc, Settings { sampler: Sampler::Detail, image: Some(image),
                canvas: Some(canvas), ..Default::default() });
        }
        compare(&doc, Settings { image: Some([22, 11]), convert_srgb: true,
            alpha: false, ..Default::default() });
        compare(&doc, Settings { image: Some([16, 15]), format: Format::Jpeg,
            ..Default::default() });
    }
}

#[test]
fn refusal_cancellation_and_sink_errors_stop_before_another_line() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let doc = scene([133, 431], 3, Depth::Sixteen);
    let s = Settings { image: Some([17, 23]), sampler: Sampler::Detail, ..Default::default() };
    let stop = Arc::new(AtomicBool::new(false));
    let ctx = Context::from_stop(stop.clone());
    assert_eq!(rows(&doc, &s, 1, &ctx, |_, _| unreachable!()).unwrap_err(), LIMIT);
    let mut calls = 0;
    let error = rows(&doc, &s, CAP, &ctx, |y, _| {
        calls += 1;
        if y == 4 { return Err("sink stopped".into()); }
        Ok(())
    }).unwrap_err();
    assert_eq!(error, "sink stopped");
    assert_eq!(calls, 5);
    let error = rows(&doc, &s, CAP, &ctx, |y, _| {
        assert_eq!(y, 0);
        stop.store(true, Ordering::Release);
        Ok(())
    }).unwrap_err();
    assert_eq!(error, ctx.checkpoint().unwrap_err());
}

fn memory() -> (Option<u64>, Option<u64>) {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let kib = |name| status.lines().find_map(|line| {
        line.strip_prefix(name)?.split_whitespace().next()?.parse().ok()
    });
    (kib("VmRSS:"), kib("VmHWM:"))
}

#[test]
#[ignore = "release-only CPU export and proof measurements on synthetic layers"]
fn synthetic_scale() {
    let filter = std::env::var("MD_SCALE_CASE").ok();
    let mut count = 0;
    for (name, src, layers, depth, sampler, dst) in [
        ("preview4", [4096, 3072], 24, Depth::Eight, Sampler::Auto, [512, 384]),
        ("preview8", [8192, 4608], 48, Depth::Sixteen, Sampler::Detail, [768, 432]),
        ("png4", [4096, 2304], 24, Depth::Sixteen, Sampler::Linear, [695, 405]),
        ("up", [1024, 768], 8, Depth::Sixteen, Sampler::Auto, [1536, 1152]),
        ("nearest", [4096, 3072], 24, Depth::Eight, Sampler::Nearest, [512, 384]),
        ("direct", [1024, 768], 8, Depth::Sixteen, Sampler::Detail, [1024, 768]),
    ] {
        if filter.as_deref().is_some_and(|s| s != name) { continue; }
        count += 1;
        let ctx = Context::standalone();
        let doc = scene(src, layers, depth);
        let mut s = Settings { sampler, ..Default::default() };
        if name == "png4" {
            s.area = Some([-7, 13, 4079, 2299]);
            s.canvas = Some(dst);
            s.image = Some([682, 389]);
        } else if name == "up" {
            s.image = Some(dst);
        }
        READS.with(|n| n.set(0));
        let start = Instant::now();
        let (out, size) = if name == "png4" {
            let mut file = Cursor::new(Vec::new());
            crate::write(&mut file, &doc, &s, CAP, &ctx).unwrap();
            (file.into_inner(), dst)
        } else {
            let p = preview(&doc, &s, dst[0], CAP, &ctx).unwrap();
            (p.rgba, [p.width, p.height])
        };
        let elapsed = start.elapsed().as_nanos() as u64;
        let reads = READS.with(Cell::get);
        let (rss, peak) = memory();
        assert_eq!(size, dst);
        assert!(reads > 0);
        let bytes = out.len();
        let pixels = if name == "png4" {
            let raw = image::load_from_memory(&out).unwrap();
            assert_eq!([raw.width(), raw.height()], dst);
            assert_eq!(raw.color(), image::ColorType::Rgba16);
            raw.to_rgba16().into_raw().into_iter().flat_map(u16::to_le_bytes).collect()
        } else { out };
        assert_eq!(pixels.len(), (dst[0] * dst[1]) as usize * if name == "png4" { 8 } else { 4 });
        assert!(pixels.iter().any(|&v| v != 0));
        let words = pixels.iter().fold(0u64, |a, &v| a.wrapping_mul(257).wrapping_add(u64::from(v)));
        println!("\nscale_profile {}", serde_json::json!({
            "case": name, "arch": std::env::consts::ARCH, "src": src, "dst": dst,
            "layers": layers, "depth": s.bits(&doc), "sampler": sampler,
            "elapsed_ns": elapsed, "source_rows": reads, "rss_kib": rss, "peak_kib": peak,
            "bytes": bytes, "words": format!("{words:016x}"),
        }));
    }
    assert_ne!(count, 0, "unknown MD_SCALE_CASE");
}
