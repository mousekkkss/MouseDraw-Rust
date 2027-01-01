//! Synthetic indexed PNG fixtures shared by the old and bounded writers.
//! File publication and flush are timed. PNG readback is outside the timer.
use super::*;
mod exact;
mod limits;
mod memo;
mod workspace;
use mousedraw_canvas::{EDGE, Layer, PIXELS, Tile, rgba16};
use std::{
    fs::File,
    hash::{DefaultHasher, Hash, Hasher},
    io::{BufReader, Cursor, Read},
    sync::Arc,
    time::Instant,
};

const CAP: usize = 64 << 20;

// Immutable sample pages keep the fixture itself small. Include unattached
// RGB, partial coverage and layers spanning non-aligned tile coordinates.
fn fixture([w, h]: Coord, count: u32) -> Document {
    let mut doc = Document::new(w, h, Depth::Sixteen).unwrap();
    doc.dpi = 147.;
    doc.paper = None;
    let mut state = 193u32;
    let mut word = || {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        (state >> 16) as u16
    };
    let pages: Vec<_> = (0..5).map(|_| {
        let pixels = (0..PIXELS).map(|i| {
            let a = if i % 17 == 0 { 0 } else if i % 7 == 0 { 65535 } else { word() };
            [word(), word(), word(), a]
        }).collect();
        Arc::new(Tile::from_pixels(pixels).unwrap())
    }).collect();
    for i in 0..count {
        if i != 0 { doc.layers.push(Layer::empty(u64::from(i + 1), "test")); }
        let layer = doc.layers.last_mut().unwrap();
        if i != 0 {
            layer.opacity = 45171;
            layer.blend = if i % 2 == 0 { Blend::Multiply } else { Blend::Normal };
            layer.mask_enabled = true;
            layer.mask_default = 48111;
            layer.mask = Some(Tiles::default());
        }
        for y in 0..h.div_ceil(EDGE) {
            for x in 0..w.div_ceil(EDGE) {
                if i != 0 && (x * 11 + y * 17 + i * 7) % (count * 2 + 1) != 0 { continue; }
                let k = (x + 2 * y + i) as usize % pages.len();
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

fn output(doc: &Document, s: &Settings, budget: usize) -> Result<Vec<u8>> {
    let mut data = Cursor::new(Vec::new());
    crate::write(&mut data, doc, s, budget, &Context::standalone())?;
    Ok(data.into_inner())
}

// The original full-raster quantizer is the exact oracle. Comparing only
// expanded RGBA would miss a reordered palette or a changed transparent index.
fn check(doc: &Document, s: &Settings, png: &[u8]) {
    let ctx = Context::standalone();
    let [w, h] = dimensions(doc, s, &ctx).unwrap();
    let mut pixels = Vec::new();
    render::rows(doc, s, CAP, &ctx, |_, row| {
        pixels.extend(row.iter().copied().map(rgba8));
        Ok(())
    }).unwrap();
    let (palette, indices) = quantize(&pixels, w as usize, s.dither, &ctx).unwrap();
    let rgb: Vec<_> = palette.iter().flat_map(|c| c[..3].iter().copied()).collect();
    let alpha: Vec<_> = palette.iter().map(|c| c[3]).collect();
    let mut reader = png::Decoder::new(Cursor::new(png)).read_info().unwrap();
    let info = reader.info();
    assert_eq!([info.width, info.height], [w, h]);
    assert_eq!(info.color_type, png::ColorType::Indexed);
    assert_eq!(info.bit_depth, png::BitDepth::Eight);
    assert_eq!(info.palette.as_deref(), Some(rgb.as_slice()));
    assert_eq!(info.trns.as_deref(), Some(alpha.as_slice()));
    assert_eq!(info.pixel_dims.as_ref().unwrap().xppu, (doc.dpi / 0.0254).round() as u32);
    if s.embed {
        assert_eq!(info.icc_profile.as_deref(), Some(render::profile(doc, s).unwrap().as_slice()));
    }
    for line in indices.chunks_exact(w as usize) {
        assert_eq!(reader.next_row().unwrap().unwrap().data(), line);
    }
    reader.finish().unwrap();
}

fn few(colors: usize) -> Document {
    let mut doc = Document::new(283, 19, Depth::Eight).unwrap();
    doc.paper = None;
    for y in 0..19 {
        for x in (0..283).step_by(128) {
            for (i, pixel) in doc.active_mut().pixels.row_mut(x, y, 283).iter_mut().enumerate() {
                let n = (x + y * 283) as usize + i;
                let slot = n % colors.max(1);
                let a = if colors == 0 || n % 29 == 0 { 0 } else { 215 };
                *pixel = rgba16([slot as u8, (slot >> 8) as u8, !slot as u8, a]);
            }
        }
    }
    doc
}

#[test]
fn exact_bins_transparency_and_switch_to_sampled_histogram_match_every_index() {
    let s = Settings { indexed: true, ..Default::default() };
    for n in [0, 1, 7, 255, 256, 257, 258] {
        let doc = few(n);
        check(&doc, &s, &output(&doc, &s, CAP).unwrap());
    }
    let mut doc = fixture([1031, 523], 3);
    for dither in [true, false] {
        let s = Settings { dither, ..s.clone() };
        check(&doc, &s, &output(&doc, &s, CAP).unwrap());
    }
    let scaled = Settings { image: Some([171, 109]), canvas: Some([179, 101]),
        area: Some([-7, 2, 1025, 534]), embed: true, rights: "sample & proof".into(), ..s };
    // Built-in ICC serialization stamps the current second. Use one
    // immutable sRGB profile for both the writer and the pixel oracle.
    let profile = render::profile(&doc, &scaled).unwrap();
    doc.assets.insert(interchange::ICC_KEY.into(), profile.into());
    check(&doc, &scaled, &output(&doc, &scaled, CAP).unwrap());
}

#[test]
fn indexed_srgb_fallback_and_embedded_profile_keep_the_exact_creation_time() {
    use mousedraw_filters::icc::{Kind, Profile};
    let s = Settings { indexed: true, embed: true, ..Default::default() };
    let mut doc = few(256);
    let srgb = || Profile::builtin(Kind::Srgb).bytes().unwrap();
    let before = srgb();
    let generated = output(&doc, &s, CAP).unwrap();
    let after = srgb();
    let reader = png::Decoder::new(Cursor::new(&generated)).read_info().unwrap();
    let icc = reader.info().icc_profile.as_deref().unwrap();
    // The six big-endian ICC creation fields must be within the actual
    // encode interval. Validate every other byte against a fresh sRGB.
    let stamp = &icc[24..36];
    assert!(&before[24..36] <= stamp && stamp <= &after[24..36]);
    let mut expected = before.to_vec();
    expected[24..36].copy_from_slice(stamp);
    assert_eq!(icc, expected.as_slice());
    doc.assets.insert(interchange::ICC_KEY.into(), expected.clone().into());
    check(&doc, &s, &generated);
    assert_eq!(generated, output(&doc, &s, CAP).unwrap());

    // Deterministically replay the observed minute boundary without a
    // sleep. Even one second of an assigned profile must survive exactly.
    for (minute, second) in [(3, 59), (4, 0)] {
        for (i, value) in [2027u16, 1, 1, 16, minute, second].into_iter().enumerate() {
            expected[24 + 2*i..26 + 2*i].copy_from_slice(&value.to_be_bytes());
        }
        doc.assets.insert(interchange::ICC_KEY.into(), expected.clone().into());
        let ordinary = output(&doc, &s, CAP).unwrap();
        check(&doc, &s, &ordinary);
        for cache in [Some(CAP), None] {
            let mut reduced = Vec::new();
            bounded::write(&mut reduced, &doc, &s, CAP, doc.dimensions(),
                &Context::standalone(), cache).unwrap();
            limits::identical(&ordinary, &reduced);
        }
    }
}

#[test]
fn cancellation_budget_and_io_failure_never_publish_an_export() {
    use std::sync::atomic::AtomicBool;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.png");
    let doc = few(17);
    let s = Settings { indexed: true, ..Default::default() };
    let ctx = Context::from_stop(Arc::new(AtomicBool::new(true)));
    let error = crate::write_file(&path, &doc, &s, CAP, &ctx).err().unwrap();
    assert_eq!(error, ctx.checkpoint().unwrap_err());
    let ctx = Context::standalone();
    let error = crate::write_file(&path, &doc, &s, 1, &ctx).err().unwrap();
    assert_eq!(error, LIMIT);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    struct Broken;
    impl Write for Broken {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("broken test sink"))
        }
        fn flush(&mut self) -> std::io::Result<()> { Ok(()) }
    }
    assert!(write(Broken, &doc, &s, CAP, &ctx).is_err());
}

fn memory() -> (Option<u64>, Option<u64>) {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let kib = |name| status.lines().find_map(|s| {
        s.strip_prefix(name)?.split_whitespace().next()?.parse().ok()
    });
    (kib("VmRSS:"), kib("VmHWM:"))
}

fn digest(bytes: &[u8]) -> String {
    let mut h = DefaultHasher::new();
    bytes.hash(&mut h);
    format!("{:016x}", h.finish())
}

// Keep verification bounded even for an 8K output. No decoded full frame
// and no compressed file are held in RAM in the measured process.
fn inspect(path: &Path, size: Coord, bytes: u64) -> [String; 4] {
    let mut file = File::open(path).unwrap();
    let mut wire = DefaultHasher::new();
    let mut remaining = bytes;
    let mut scratch = [0u8; 16384];
    while remaining > 0 {
        let n = remaining.min(scratch.len() as u64) as usize;
        file.read_exact(&mut scratch[..n]).unwrap();
        wire.write(&scratch[..n]);
        remaining -= n as u64;
    }
    drop(file);
    let file = BufReader::new(File::open(path).unwrap());
    let mut reader = png::Decoder::new(file).read_info().unwrap();
    let info = reader.info();
    assert_eq!([info.width, info.height], size);
    assert_eq!(info.color_type, png::ColorType::Indexed);
    assert_eq!(info.bit_depth, png::BitDepth::Eight);
    let palette = info.palette.as_deref().unwrap();
    let alpha = info.trns.as_deref().unwrap();
    assert_eq!(palette.len(), alpha.len() * 3);
    let colors = alpha.len();
    let palette = digest(palette);
    let alpha = digest(alpha);
    let mut indices = DefaultHasher::new();
    for _ in 0..size[1] {
        let scan = reader.next_row().unwrap().unwrap();
        let line = scan.data();
        assert_eq!(line.len(), size[0] as usize);
        assert!(line.iter().all(|&n| usize::from(n) < colors));
        line.hash(&mut indices);
    }
    reader.finish().unwrap();
    [format!("{:016x}", wire.finish()), format!("{:016x}", indices.finish()), palette, alpha]
}

#[test]
#[ignore = "one synthetic indexed PNG in a fresh process, including durable publication"]
fn indexed_profile() {
    let case = std::env::var("MD_INDEX_CASE").unwrap();
    let mib: usize = std::env::var("MD_INDEX_MIB").unwrap().parse().unwrap();
    let (size, layers, dither, high) = match case.as_str() {
        "ink4" => ([4096, 3072], 24, true, 128),
        "art8" => ([8192, 8192], 1, false, 512),
        "wide16" => ([16384, 2048], 1, true, 256),
        _ => panic!("unknown MD_INDEX_CASE"),
    };
    let doc = fixture(size, layers);
    let s = Settings { indexed: true, dither, ..Default::default() };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("indexed.png");
    let ctx = Context::standalone();
    let initial = memory().0;
    let start = Instant::now();
    let result = crate::write_file(&path, &doc, &s, mib << 20, &ctx);
    let ns = start.elapsed().as_nanos() as u64;
    let (rss, peak) = memory();
    let (status, bytes, signatures) = match result {
        Ok(report) => {
            assert_eq!(report.count, 1);
            let bytes = std::fs::metadata(&path).unwrap().len();
            assert!(bytes > 0);
            assert_eq!(bytes, report.bytes);
            ("ok", bytes, inspect(&path, size, bytes).map(Some))
        }
        Err(error) => {
            assert_eq!(error, LIMIT);
            assert!(mib < high && !path.exists());
            assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
            ("budget", 0, [None, None, None, None])
        }
    };
    let [wire, indices, palette, alpha] = signatures;
    println!("\nindexed_png_profile {}", serde_json::json!({
        "case": case, "budget_mib": mib, "arch": std::env::consts::ARCH,
        "size": size, "layers": layers, "dither": dither, "status": status,
        "elapsed_ns": ns, "initial_kib": initial, "rss_kib": rss, "peak_kib": peak,
        "bytes": bytes, "wire": wire, "indices": indices, "palette": palette, "alpha": alpha,
    }));
}
