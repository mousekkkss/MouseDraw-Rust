//! Isolate stage, verification, durable incremental I/O and cover work.
//! Unchanged test source also runs against the release tree.
use super::*;
#[cfg(target_os = "linux")]
mod shortage;
use mousedraw_canvas::{EDGE, PIXELS};
use mousedraw_workset::{Priority, Scheduler};
use std::time::Instant;

fn generate(edge: u32, count: u32, entries: u32, clip: bool) -> Document {
    let mut d = Document::new(edge, edge, Depth::Sixteen).unwrap();
    let cols = edge / EDGE;
    d.paper = Some([65301, 59991, 64037, 65535]);
    for k in 0..count {
        if k > 0 { d.layers.push(Layer::empty(u64::from(k + 1), "sheet")); }
        let layer = d.layers.last_mut().unwrap();
        layer.clip = clip && k % 4 == 3;
        layer.opacity = 61136;
        if k % 7 == 4 { layer.blend = Blend::Multiply; }
        if k % 5 == 1 {
            layer.mask = Some(Tiles::default());
            layer.mask_enabled = true;
            layer.mask_default = 65535;
        }
        for i in 0..entries {
            let slot = (k * 217 + i * 17) % (cols * cols);
            let pos = [slot % cols, slot / cols];
            let mut r = 0x548a_f6ad ^ (k * 71 + i);
            let mut next = || {
                r = r.wrapping_mul(1664525).wrapping_add(1013904223);
                (r >> 16) as u16
            };
            let pixels = (0..PIXELS).map(|at| {
                let p = [next(), next(), next(), if at % 11 == 0 { 0 } else { next() }];
                match i % 4 {
                    0 => p,
                    1 => p.map(|c| (c >> 8) * 257),
                    2 => [p[0], p[1], p[2], 65535],
                    _ => [p[0] & 15, 4217, 9998, (at / 64) as u16],
                }
            }).collect();
            layer.pixels.set(pos, Some(Arc::new(Tile::from_pixels(pixels).unwrap())));
            if let Some(m) = &mut layer.mask {
                let alpha = (0..PIXELS).map(|_| [0, 0, 0, next()]).collect();
                m.set(pos, Some(Arc::new(Tile::from_pixels(alpha).unwrap())));
            }
        }
    }
    d
}

fn measure(edge: u32, layers: u32, entries: u32, clip: bool, ctx: &Context) -> Result<()> {
    let dir = tempdir().unwrap();
    let file = dir.path().join("test.mds");
    let document = generate(edge, layers, entries, clip);
    checkpoint(&file, &document, None, 1, ctx)?;
    drop(document);
    let start = Instant::now();
    let (mut doc, base) = load_with_limit(&file, 512 << 20, ctx)?;
    let open_us = start.elapsed().as_micros();
    let retained: usize = doc.layers.iter().flat_map(|l| std::iter::once(&l.pixels)
        .chain(l.mask.iter())).flat_map(|p| p.iter()).map(|(_, t)| t.buffer_bytes()).sum();
    let start = Instant::now();
    let cover = thumbnail::render(&doc, ctx)?.unwrap();
    let cover_us = start.elapsed().as_micros();
    let mut temp = tempfile::tempfile().unwrap();
    temp.seek(SeekFrom::Start(START)).unwrap();
    let start = Instant::now();
    let prepared = write::stage(&mut temp, &doc, write::Capture {
        at: START, version: write::version(1, 1), previous: None, prior: None,
        disk: None, cover: write::Cover::Skip,
    }, ctx)?;
    let capture_us = start.elapsed().as_micros();
    let start = Instant::now();
    prepared.verify(&mut temp, 0, ctx)?;
    let verify_us = start.elapsed().as_micros();
    drop((temp, prepared));
    for i in 0..entries.min(14) {
        let pos = i * 17;
        doc.layers[0].pixels.row_mut(pos % (edge / EDGE) * EDGE, pos / (edge / EDGE) * EDGE, edge)[0]
            = [2513 + i as u16, 3, 50193, 0];
    }
    let start = Instant::now();
    let journal = checkpoint_log(&file, &doc, Some(&base), 2, ctx)?;
    let journal_us = start.elapsed().as_micros();
    assert_eq!(journal.stats.encoded_tiles, u64::from(entries.min(14)));
    doc.layers[0].pixels.row_mut(0, 0, edge)[0][1] += 1;
    let start = Instant::now();
    let saved = save(&file, &doc, Some(&journal.stamp), 3, ctx)?;
    let save_us = start.elapsed().as_micros();
    assert_eq!(saved.stats.encoded_tiles, 1);
    let start = Instant::now();
    let (again, stamp) = load_with_limit(&file, 512 << 20, ctx)?;
    let reopen_us = start.elapsed().as_micros();
    assert_eq!(stamp.generation, 3);
    let updated = preview(&file)?;
    assert_eq!(updated, thumbnail::render(&again, ctx)?.unwrap());
    assert_same(&doc, &again);
    println!("io_phase {}", serde_json::json!({
        "edge": edge, "layers": layers, "clip": clip, "retained": retained, "open_us": open_us,
        "cover_us": cover_us, "capture_us": capture_us, "verify_us": verify_us, "save_us": save_us,
        "journal_us": journal_us, "reopen_us": reopen_us, "bytes": saved.stats.written_bytes,
        "cover": block::digest(block::THUMB, &cover), "after": block::digest(block::THUMB, &updated)
    }));
    Ok(())
}

#[test]
#[ignore = "disk, synthetic release measurements"]
fn disk_pressure() {
    let pool = Scheduler::new(1, 4, 512 << 20).unwrap();
    pool.set_parallel_limits(Some((512 << 20, 1)));
    pool.submit(Priority::Interactive, 512 << 20, |ctx| {
        for (edge, layers, entries, clip) in [
            (4096, 48, 16, false),
            (8192, 128, 8, false),
            (16384, 128, 4, true),
        ] {
            measure(edge, layers, entries, clip, ctx)?;
        }
        Ok(())
    }).unwrap().join().unwrap();
}

/// Measure the actual save lane. Standalone verification cannot hide
/// per-layer throttling in either cover generation or publication.
#[test]
#[ignore = "scheduled low-memory save with an active or idle pen"]
fn scheduled_pressure() {
    let edge: u32 = std::env::var("MOUSEDRAW_BUSY_EDGE").unwrap().parse().unwrap();
    let layers = if edge == 4096 { 48 } else { 128 };
    assert!(matches!(edge, 4096 | 8192 | 16384));
    let pool = Scheduler::new(2, 4, 256 << 20).unwrap();
    pool.set_parallel_limits(Some((96 << 20, 1)));
    for drawing in [false, true] {
        pool.set_drawing(drawing);
        pool.adapt(mousedraw_workset::Load {
            low_memory: true, available_mib: 160, ..Default::default()
        });
        pool.submit(Priority::Save, 48 << 20, move |ctx| {
            let dir = tempdir().unwrap();
            let path = dir.path().join("active.mds");
            let plain = Context::standalone();
            let mut doc = generate(edge, layers, 2, true);
            let base = checkpoint(&path, &doc, None, 1, &plain)?;
            doc.layers[0].pixels.row_mut(0, 0, edge)[0] = [31, 24321, 1234, 34121];
            let start = Instant::now();
            let journal = checkpoint_log(&path, &doc, Some(&base.stamp), 2, ctx)?;
            let journal_us = start.elapsed().as_micros();
            doc.layers[0].pixels.row_mut(0, 0, edge)[0][0] += 1;
            let start = Instant::now();
            let saved = save(&path, &doc, Some(&journal.stamp), 3, ctx)?;
            let save_us = start.elapsed().as_micros();
            assert_eq!(saved.stats.encoded_tiles, 1);
            let start = Instant::now();
            let (again, stamp) = load_with_limit(&path, 256 << 20, &plain)?;
            let reopen_us = start.elapsed().as_micros();
            assert_eq!(stamp.generation, 3);
            assert_same(&doc, &again);
            let expected = thumbnail::render(&doc, &plain)?.unwrap();
            let actual = preview(&path)?;
            assert_eq!(expected, actual);
            println!("io_phase {}", serde_json::json!({
                "edge": edge, "layers": layers, "drawing": drawing, "journal_us": journal_us,
                "save_us": save_us, "reopen_us": reopen_us, "bytes": saved.stats.written_bytes,
                "cover": block::digest(block::THUMB, &expected), "after": block::digest(block::THUMB, &actual)
            }));
            Ok(())
        }).unwrap().join().unwrap();
    }
}

/// Alternating *separate executables* share the same generation chain.
/// This opt-in fixture only writes inside the harness' empty temp directory.
#[test]
#[ignore = "requires the version exchange harness"]
fn interchange() {
    let round: u64 = std::env::var("MOUSEDRAW_EXCHANGE").unwrap().parse().unwrap();
    assert!((1..=4).contains(&round));
    let ctx = Context::standalone();
    let apply = |d: &mut Document, generation: u64| {
        let x = (generation * 53 % u64::from(d.width)) as u32;
        let y = (generation * 47 % u64::from(d.height)) as u32;
        let v = (generation as u16) * 1931;
        d.layers[0].pixels.row_mut(x, y, d.width)[0] = [v, 3791, !v, 0];
        d.metadata.insert("fixture.seq".into(), generation.to_string().into());
    };
    for (case, mut expected) in [scene(), generate(4096, 48, 3, true),
                                 generate(8192, 128, 2, true)].into_iter().enumerate() {
        let path = format!("generated-exchange-{case}.mds");
        let (mut doc, stamp) = if round == 1 {
            assert!(!Path::new(&path).exists());
            (expected.clone(), None)
        } else {
            let (actual, stamp) = load_with_limit(&path, 256 << 20, &ctx).unwrap();
            assert_eq!(stamp.generation, round - 1);
            for step in 1..round { apply(&mut expected, step); }
            assert_same(&expected, &actual);
            assert_eq!(preview(&path).unwrap(), thumbnail::render(&expected, &ctx).unwrap().unwrap());
            (actual, Some(stamp))
        };
        apply(&mut doc, round);
        apply(&mut expected, round);
        let saved = save(&path, &doc, stamp.as_ref(), round, &ctx).unwrap();
        assert_eq!(saved.stamp.generation, round);
        let (verified, _) = load_with_limit(&path, 256 << 20, &ctx).unwrap();
        assert_same(&expected, &verified);
        println!("io_exchange round={round} case={case} bytes={}", saved.stats.written_bytes);
    }
}
