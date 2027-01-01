//! Run in an isolated process under an optional OS address-space limit.
//! Timings measure CPU/worker completion, never panel presentation.
use super::*;
use mousedraw_canvas::{
    Layer, Tile,
    tiles::{BYTES, EDGE, PIXELS, SIDE},
};
use mousedraw_mds as mds;
use mousedraw_workset::{Context, Priority};
use sha2::{Digest, Sha256};
use std::sync::Arc;

pub(in crate::paint) mod complex;
mod profile;
mod sustain;

fn fixture(edge: u32, layers: u32, depth: Depth, textured: bool) -> Document {
    layered_fixture(edge, layers, depth, textured, 0)
}

pub(crate) fn layered_fixture(edge: u32, layers: u32, depth: Depth, textured: bool, full: u32) -> Document {
    assert!(full <= 4 && full + 1 < layers && (full == 0 || edge <= 4096));
    let mut doc = Document::new(edge, edge, depth).unwrap();
    let active = doc.layers.pop().unwrap();
    let grid = edge / EDGE;
    let independent = std::env::var_os("MD_TEST_UNIQUE_PLANES").is_some();
    let painted = std::env::var("MD_TEST_EDIT_BASE").ok();
    let word = |n: u32| match depth {
        Depth::Eight => (n as u8 as u16) * 257,
        Depth::Sixteen => n as u16,
    };
    for k in 0..layers - 1 {
        let mut layer = Layer::empty(k as u64 + 2, "背景");
        layer.visible = k % 9 != 0;
        if k % 5 == 0 {
            layer.mask = Some(Tiles::default());
            layer.mask_enabled = true;
            layer.mask_default = 65535;
        }
        let entire = (1..=full).contains(&k);
        let pages = if entire { grid * grid } else { grid.min(20) };
        for i in 0..pages {
            let slot = if entire { i } else { (k * 7 + i * 17) % (grid * grid) };
            let key = [slot % grid, slot / grid];
            let id = (k * if independent {1031} else {41} + i + 1) * 31;
            let mut rng = id;
            let pixels = (0..PIXELS)
                .map(|p| {
                    let x = (p % SIDE) as u32;
                    let y = (p / SIDE) as u32;
                    if entire && k == 1 && painted.as_deref() == Some("tint") {
                        rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
                        return [word(id),word(id + 31),word(id + 15337),word(rng >> 11)];
                    }
                    if entire || textured || id % 8 == 0 {
                        if independent {
                            let mut sample = || {
                                rng ^= rng << 13;
                                rng ^= rng >> 17;
                                rng ^= rng << 5;
                                word(rng)
                            };
                            return [sample(), sample(), sample(), 65535];
                        }
                        rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
                        return [word(rng >> 8), word(rng >> 16), word(rng >> 24), 65535];
                    }
                    // Stripes, transparent RGB and flat regions. Every page
                    // has its own identity, even on an otherwise empty plane.
                    let n = id + x * 3 + y / (4 + id % 13);
                    [
                        word(id / 256),
                        word(id),
                        word(n),
                        if x < 5 { 0 } else { word(n * 7) },
                    ]
                })
                .collect();
            let tile = Tile::from_pixels(pixels).unwrap();
            // Fixture construction must not inflate the measured peak.
            layer
                .pixels
                .set(key, Some(Arc::new(tile.compact_rows().unwrap_or(tile))));
            if let Some(mask) = &mut layer.mask {
                let tile = Tile::from_pixels(vec![[0, 0, 0, word(id * 19)]; PIXELS]).unwrap();
                mask.set(key, Some(Arc::new(tile.compact_rows().unwrap())));
            }
        }
        doc.layers.push(layer);
    }
    doc.layers.push(active);
    if painted.is_some() {
        assert_eq!(full, 1);
        let first_full = doc.layers.remove(1);
        doc.active = first_full.id;
        doc.layers.push(first_full);
        assert_eq!(doc.current_plane().len(), (grid * grid) as usize);
    }
    doc.validate().unwrap();
    doc
}

// Use the same complete pixel stream as before. A diagnostic hash must
// not need another 128 KiB allocation while a writer is under pressure.
fn hash_page(target: &mut Sha256, tile: &Tile) {
    if let Some(raw) = tile.contiguous_pixels() {
        target.update(bytemuck::cast_slice(raw));
    } else {
        let mut buf = [[0; 4]; SIDE];
        for y in 0..SIDE {
            target.update(bytemuck::cast_slice(tile.scan(y * SIDE, &mut buf)));
        }
    }
}

fn fingerprint(doc: &Document) -> (String, usize) {
    let mut hash = Sha256::new();
    let mut bytes = 0;
    for layer in &doc.layers {
        hash.update(layer.id.to_le_bytes());
        hash.update([u8::from(layer.visible), u8::from(layer.mask_enabled)]);
        for tiles in std::iter::once(&layer.pixels).chain(&layer.mask) {
            hash.update((tiles.len() as u64).to_le_bytes());
            for (xy, tile) in tiles.iter() {
                hash.update(bytemuck::bytes_of(&xy));
                bytes += tile.buffer_bytes();
                hash_page(&mut hash, tile);
            }
        }
    }
    (format!("{:x}", hash.finalize()), bytes)
}

#[test]
#[ignore = "synthetic layered document and worker replay for a separate, memory-limited process"]
fn synthetic_small_device() {
    let number = |name, default| std::env::var(name).map_or(default, |v| v.parse::<u32>().unwrap());
    let edge = number("MD_TEST_CANVAS_EDGE", 2048);
    let total_mib = number("MD_TEST_MEMORY_MIB", 2048);
    let textured = number("MD_TEST_TEXTURED", 0) != 0;
    let (layers, depth) = match edge {
        1024 => (8, Depth::Eight),
        2048 => (24, Depth::Sixteen),
        4096 => (48, Depth::Eight),
        8192 => (128, Depth::Sixteen),
        _ => panic!("choose 1024, 2048, 4096 or 8192"),
    };
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("layers.mds");
    let ctx = Context::standalone();
    let initial = {
        let doc = fixture(edge, layers, depth, textured);
        mds::checkpoint(&path, &doc, None, 1, &ctx).unwrap();
        fingerprint(&doc).0
    };
    let mut d = crate::desk::Desk::new(root.path().to_owned(), true, None);
    d.event(crate::Event::MemoryBudget {
        total_mib,
        available_mib: total_mib * 2 / 3,
        low: false,
    });
    d.poll_resources();
    let pool = d.resources.queue().unwrap();
    let cap = d.resources.limits.bytes();
    let reopen = || {
        let file = path.clone();
        pool.submit(Priority::Interactive, cap, move |ctx| {
            mds::load_with_limit(file, cap, ctx)
        })
        .unwrap()
        .join()
        .unwrap()
    };
    let start = Instant::now();
    let (doc, base) = reopen();
    let open_us = start.elapsed().as_micros();
    assert_eq!(doc.layers.len(), layers as usize);
    let (before, loaded_bytes) = fingerprint(&doc);
    assert_eq!(before, initial);
    let raw_bytes = doc.stored_tiles() * BYTES;
    d.editor = Editor::new(doc);
    let mut timings = Vec::new();
    let mut ready = Sha256::new();
    for i in 0..32_u64 {
        let size = if i % 8 == 7 { 512. } else { 14. };
        let spec = StrokeSpec {
            brush: Brush {
                size,
                spacing: 0.1,
                opacity: 0.87,
                stabilization: 0.,
                ..Brush::studio_default(Tool::Brush)
            },
            seed: 138 + i,
            color: [775, 35317, (i * 1933) as u16, 65535],
            tool: Tool::Brush,
        };
        let at = |t: u64| {
            InkPoint::new(
                (edge / 2 - 460) as f32 + 28. * t as f32,
                (edge / 2) as f32 - 392. + (i * 25) as f32 + (t % 4) as f32,
                0.65 + (t % 5) as f32 * 0.07,
                i * 200_000 + t * 4167,
            )
        };
        let start = Instant::now();
        assert!(d.paint.start(&mut d.editor, spec, at(0)));
        for t in 1..32 {
            d.paint.point(&mut d.editor, at(t));
            if t % 8 == 0 {
                d.paint
                    .packet_complete(&mut d.editor, &mut d.timing, Instant::now());
            }
        }
        let release = Instant::now();
        d.paint.release_at(&mut d.editor, at(32), release);
        d.paint.finish_all(&mut d.editor, &mut d.timing);
        timings.push((
            size as u32,
            start.elapsed().as_micros(),
            release.elapsed().as_micros(),
        ));
        assert!(d.paint.worker_available());
        assert_eq!(d.editor.history_cursor(), i as usize + 1);
        for (key, p) in d.editor.doc().current_plane().iter() {
            ready.update(bytemuck::bytes_of(&key));
            hash_page(&mut ready, p);
        }
    }
    assert_eq!((d.paint.committed, d.paint.backlog()), (32, 0));
    let (painted, painted_bytes) = fingerprint(d.editor.doc());
    for _ in 0..32 {
        assert!(d.editor.undo());
    }
    assert_eq!(fingerprint(d.editor.doc()).0, initial);
    for _ in 0..32 {
        assert!(d.editor.redo());
    }
    assert_eq!(fingerprint(d.editor.doc()).0, painted);
    let start = Instant::now();
    let saved = mds::save_with_limit(&path, d.editor.doc(), Some(&base), 2, cap, &ctx).unwrap();
    let save_us = start.elapsed().as_micros();
    drop(d);
    let (fresh, stamp) = reopen();
    assert_eq!(stamp.generation, saved.stamp.generation);
    assert_eq!(fingerprint(&fresh).0, painted);
    eprintln!(
        "small_device {}",
        serde_json::json!({
            "edge": edge, "layers": layers, "bits": if depth == Depth::Eight { 8 } else { 16 },
            "total_mib": total_mib, "textured": textured, "raw_bytes": raw_bytes,
            "loaded_bytes": loaded_bytes, "painted_bytes": painted_bytes,
            "open_us": open_us, "save_us": save_us, "size_total_release_us": timings,
            "initial": initial, "painted": painted, "progress": format!("{:x}", ready.finalize()),
            "undo": 32, "redo": 32, "reopened": true
        })
    );
}
