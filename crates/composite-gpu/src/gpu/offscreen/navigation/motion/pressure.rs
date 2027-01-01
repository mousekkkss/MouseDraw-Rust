//! Measure a complete trim, a source-only trim and a warm 24 MiB control.
//! The middle operation is an experiment local to this test. It neither
//! changes policy nor requires a real memory warning or a device surface.
use super::*;
use mousedraw_canvas::Tile;

mod resize;
mod raster;

const NORMAL: u64 = 64 << 20;
const LOW: u64 = 24 << 20;
const VISIBLE: u32 = 381;

fn position(k: u32, i: u32) -> Coord {
    let slot = k * 7 + i * 17;
    let width = SIZE / EDGE;
    [slot % width, slot / width]
}

// Match mds::tests::layered::android_open_fixture, including sharing the
// one constant mask block as a decoded file does. No file or input asset.
fn gallery() -> Document {
    let mut doc = Document::new(SIZE, SIZE, Depth::Sixteen).unwrap();
    let active = doc.layers.pop().unwrap();
    let mask = Arc::new(Tile::from_pixels(vec![[0, 0, 0, 32896]; tiles::PIXELS]).unwrap());
    for k in 0..127u32 {
        let mut layer = Layer::empty(u64::from(k + 2), "Synthetic");
        if k % 5 == 2 {
            layer.mask = Some(Tiles::default());
            layer.mask_default = u16::MAX;
        }
        for i in 0..3 {
            let coord = position(k, i);
            let mut r = 0x548a_f6ad ^ (k * 13 + i);
            let colors = (0..tiles::PIXELS).map(|_| {
                r = r.wrapping_mul(1664525).wrapping_add(1013904223);
                [(r >> 24) as u16, (r >> 16) as u8 as u16, r as u8 as u16, 255]
                    .map(|v| v * 257)
            }).collect();
            layer.pixels.set(coord, Some(Arc::new(Tile::from_pixels(colors).unwrap())));
            if let Some(m) = &mut layer.mask { m.set(coord, Some(mask.clone())); }
        }
        doc.layers.push(layer);
    }
    doc.layers.push(active);
    doc.validate().unwrap();
    assert_eq!(doc.layers.len(), 128);
    assert_eq!(doc.layers.iter().filter(|l| l.mask.is_some()).count(), 25);
    doc
}

fn mark(plane: &mut Tiles, [x, y]: Coord) {
    for row in 40..56 {
        plane.row_mut(x * EDGE, y * EDGE + row, SIZE)[32..64]
            .fill([61111, 18000, 12345, 47000]);
    }
}

fn project(gpu: &mut Gpu, doc: &Document, budget: u64) -> Sample {
    let sample = measure(gpu, FAR, 0., |p, corners| {
        crate::paint_budgeted(p, doc, corners, budget, None)
    });
    assert_eq!(sample.stats.level, 3);
    assert!(sample.stats.resident_bytes <= budget);
    sample
}

#[derive(Clone, Copy)]
enum Keep { Nothing, Output, Hot }

impl Keep {
    fn name(self) -> &'static str {
        match self {
            Self::Nothing => "cold",
            Self::Output => "output",
            Self::Hot => "hot",
        }
    }

    // Count logical GPU allocations surviving from the preceding frame.
    // Charge the new, smaller source allocation to this timed operation.
    // Driver pools and deferred destruction are outside Stats accounting.
    fn reset(self, gpu: &mut Gpu, before: Stats) -> u64 {
        match self {
            Self::Nothing => {
                crate::trim(&mut gpu.renderer);
                0
            }
            Self::Hot => before.resident_bytes,
            Self::Output => {
                let state = gpu.renderer.callback_resources.get_mut::<State>().unwrap();
                assert_eq!(state.frames.len(), 1);
                assert!(!state.prepared && state.used == 0);
                let frame = &mut state.frames[0];
                assert!(frame.lut.is_none());
                assert_eq!(frame.merged.pages, 1);
                let kept = BOOKKEEPING + PAGE_BYTES;
                // As in pages(): reserve one overview page even if the
                // next edit ends up reusing every output slot.
                let raw = ((LOW - kept - PAGE_BYTES) / PAGE_BYTES) as u32;
                assert!(raw > 0 && raw < frame.sources.pages);
                frame.source_bind = None;
                frame.scratch = None;
                frame.raw_cache = SourceCache::default();
                frame.sources.data.destroy();
                frame.sources = Atlas::new(&gpu.device, raw, false);
                kept
            }
        }
    }
}

#[test]
#[ignore = "paired pressure trims on 381 visible Android gallery tiles, Vulkan or DX12"]
fn layered_trim_frames() {
    let mut gpu = pollster::block_on(Gpu::new());
    gpu.output = texture(&gpu.device, "Gallery trim", [WIDTH_PX, HEIGHT_PX, 1], FORMAT,
        TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC);
    let base = gallery();
    let mut edited = base.clone();
    // A masked page near the end of the last source batches. The previous
    // allocation remains available for an exact partial update when warm.
    mark(&mut edited.layers[122].pixels, position(122, 2));
    let mut added = base.clone();
    mark(&mut added.active_mut().pixels, EDIT);
    let startup = project(&mut gpu, &base, NORMAL);
    startup.log("gpu_trim_startup", "first");
    assert_eq!(startup.stats.visible_tiles, VISIBLE);
    assert_eq!(startup.stats.uploaded_tiles, VISIBLE + 1);
    let initial = Pixels::capture(&gpu, startup.stats);

    let mut references = Vec::new();
    for (case, doc, visible, changed) in [
        ("same", &base, VISIBLE, 0),
        ("edit", &edited, VISIBLE, 1),
        ("add", &added, VISIBLE + 1, 1),
    ] {
        crate::trim(&mut gpu.renderer);
        let check = project(&mut gpu, doc, LOW);
        let expected = Pixels::capture(&gpu, check.stats);
        assert_eq!(expected.changes(Some(&initial)).0, changed);
        assert_eq!(expected.screen != initial.screen, changed != 0);
        let digest = expected.digest();
        // The hot control must already fit the target budget. Do not count
        // a resize as an ordinary cache hit.
        let paths = [Keep::Nothing, Keep::Output, Keep::Hot];
        for round in 0..3 {
            for step in 0..paths.len() {
                let keep = paths[(step + round) % paths.len()];
                crate::trim(&mut gpu.renderer);
                let prime_budget = if matches!(keep, Keep::Hot) { LOW } else { NORMAL };
                let before = project(&mut gpu, &base, prime_budget).stats;
                assert_eq!(before.composited_tiles, VISIBLE);
                let start = Instant::now();
                let kept = keep.reset(&mut gpu, before);
                let reset_us = start.elapsed().as_micros();
                let sample = project(&mut gpu, doc, LOW);
                let total_us = start.elapsed().as_micros();
                let s = sample.stats;
                let mode = keep.name();
                let rebuilt = if matches!(keep, Keep::Nothing) { visible } else { changed as u32 };
                assert_eq!(s.visible_tiles, visible);
                assert_eq!((s.composited_tiles, s.reused_tiles), (rebuilt, visible - rebuilt));
                match keep {
                    Keep::Nothing => {
                        assert_eq!(s.uploaded_tiles, visible + 1);
                        assert_eq!(s.composited_pixels, u64::from(visible * EDGE * EDGE));
                    }
                    _ if changed == 0 => {
                        assert_eq!((s.uploaded_tiles, s.upload_bytes, s.batches), (0, 0, 0));
                    }
                    Keep::Output => {
                        assert_eq!(s.uploaded_tiles, if case == "edit" { 2 } else { 1 });
                        assert_eq!(s.upload_bytes, u64::from(s.uploaded_tiles) * tiles::BYTES as u64);
                    }
                    Keep::Hot => assert_eq!(s.uploaded_tiles, 1),
                }
                let seen = Pixels::capture(&gpu, s);
                assert!(seen.atlas == expected.atlas, "{mode} {case} atlas");
                assert!(seen.screen == expected.screen, "{mode} {case} screen");
                sample.log(&format!("gpu_trim case={case} round={round} before_bytes={} \
                    kept_bytes={kept} resident_bytes={} reset_us={reset_us} total_us={total_us} \
                    digest={digest:016x}", before.resident_bytes, s.resident_bytes), mode);
            }
        }
        references.push((case, doc, expected));
    }

    // Exercise the production budget check without a test reset between
    // frames. 40 MiB can hold the larger atlas but not its migration copy.
    // The return to the original document also removes any added grid cell.
    for (case, doc, expected) in references {
        for round in 0..3 {
            // Prime identically to the cold and source-only controls. An
            // added, then removed, cell could otherwise still have a slot.
            crate::trim(&mut gpu.renderer);
            let mut before = project(&mut gpu, &base, NORMAL).stats;
            for (direction, target, oracle, budget, pages, uploads) in [
                ("shrink", doc, &expected, LOW, 9, match case { "edit" => 2, "add" => 1, _ => 0 }),
                ("grow", &base, &initial, 40 << 20, 16, if case == "edit" { 2 } else { 0 }),
            ] {
                let raw = |gpu: &Gpu| {
                    gpu.renderer.callback_resources.get::<State>().unwrap().frames[0].sources.pages
                };
                let old = raw(&gpu);
                let start = Instant::now();
                let sample = project(&mut gpu, target, budget);
                let total_us = start.elapsed().as_micros();
                let s = sample.stats;
                assert_ne!(old, pages);
                assert_eq!(raw(&gpu), pages);
                assert_eq!(s.composited_tiles, u32::from(uploads != 0));
                assert_eq!(s.reused_tiles + s.composited_tiles, s.visible_tiles);
                assert_eq!(s.uploaded_tiles, uploads);
                assert_eq!(s.upload_bytes, u64::from(uploads) * tiles::BYTES as u64);
                let seen = Pixels::capture(&gpu, s);
                assert!(seen.atlas == oracle.atlas, "{direction} {case} atlas");
                assert!(seen.screen == oracle.screen, "{direction} {case} screen");
                sample.log(&format!("gpu_resize case={case} round={round} raw_before={old} \
                    raw_after={pages} before_bytes={} resident_bytes={} total_us={total_us} \
                    digest={:016x}", before.resident_bytes, s.resident_bytes, seen.digest()), direction);
                before = s;
            }
        }
    }
}
