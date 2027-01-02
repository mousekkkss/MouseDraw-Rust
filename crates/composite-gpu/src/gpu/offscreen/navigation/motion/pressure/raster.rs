//! Same-device comparison for a single raster over transparent black.
//! Alternate both production composition and the direct reduction path.
use super::*;

fn covered() -> Document {
    // Similar cold-view population to a layered gallery project after
    // drawing, with both newly covered tiles and real overlaps.
    let mut doc = gallery();
    for k in 0..832u32 {
        let coord = [k % 52 + 6, k / 52 + 6];
        let words = (0..tiles::PIXELS as u32).map(|i| {
            let sample = (i * 307 + k * 331) as u16;
            [!sample, sample.rotate_left(3), sample, sample.wrapping_mul(37)]
        }).collect();
        let tile = Arc::new(Tile::from_pixels(words).unwrap());
        doc.active_mut().pixels.set(coord, Some(tile));
    }
    doc.active_mut().opacity = 52741;
    doc.validate().unwrap();
    doc
}

fn run(gpu: &mut Gpu, case: &str, doc: &Document, zoom: f32, angle: f32, budget: u64) {
    struct Reset;
    impl Drop for Reset { fn drop(&mut self) { USE_RASTER.set(true); } }
    let _reset = Reset;
    let mut expected: Option<Pixels> = None;
    let mut controls = None;
    for (i, direct) in [false, true, false, true, true, false, true, false, false, true]
        .into_iter().enumerate()
    {
        crate::trim(&mut gpu.renderer);
        USE_RASTER.set(direct);
        DIRECT_TILES.set(0);
        let sample = measure(gpu, zoom, angle, |p, corners| {
            crate::paint_budgeted(p, doc, corners, budget, None)
        });
        let s = sample.stats;
        let count = DIRECT_TILES.get();
        assert!(s.resident_bytes <= budget && s.visible_tiles != 0);
        if direct && case == "mixed" {
            assert_eq!(count, 0, "two isolated jobs should not split a mixed batch");
        } else if direct && (2..=4).contains(&s.level) {
            assert!(count > 0 && count <= s.composited_tiles, "{case} {count} {s:?}");
        } else {
            assert_eq!(count, 0);
        }
        let seen = Pixels::capture(gpu, s);
        if let Some(old) = &expected {
            assert!(old.atlas == seen.atlas, "{case} atlas");
            assert!(old.screen == seen.screen, "{case} screen");
            let mut comparable = s;
            // L2 flat batches never needed a native intermediate.
            if count == s.composited_tiles && count != 0 && s.level >= 3 {
                comparable.resident_bytes += PAGE_BYTES;
                comparable.atlas_bytes += PAGE_BYTES;
            }
            assert_eq!(controls, Some(comparable));
        } else {
            expected = Some(seen);
            controls = Some(s);
        }
        if i >= 2 {
            let digest = expected.as_ref().unwrap().digest();
            sample.log(&format!("gpu_direct case={case} i={i} direct={count} digest={digest:016x} resident_bytes={}", s.resident_bytes),
                       if direct { "raster" } else { "general" });
        }
    }
}

#[test]
#[ignore = "same GPU, cold source/target atlases, exact RGBA16 and display readback"]
fn isolated_raster_frames() {
    let mut gpu = pollster::block_on(Gpu::new());
    gpu.output = texture(&gpu.device, "Single raster view", [WIDTH_PX, HEIGHT_PX, 1], FORMAT,
        TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC);
    let doc = gallery();
    run(&mut gpu, "open", &doc, FAR, 0., NORMAL);
    run(&mut gpu, "half", &doc, FAR * 0.5, 0., NORMAL);
    run(&mut gpu, "near", &doc, NEAR, 0.17, LOW);
    run(&mut gpu, "mixed", &sparse(), FAR, -0.08, NORMAL);
    run(&mut gpu, "painted", &covered(), FAR, 0., NORMAL);
    first_overlap(&mut gpu, &doc);
}

// Start without an overview attachment, edit one masked stack over an
// existing tile, then restore it. The first real overlap must create a
// native intermediate without invalidating unrelated output slots.
fn first_overlap(gpu: &mut Gpu, base: &Document) {
    crate::trim(&mut gpu.renderer);
    let first = project(gpu, base, LOW).stats;
    let plain = Pixels::capture(gpu, first);
    let warm = project(gpu, base, LOW).stats;
    assert_eq!((warm.upload_bytes, warm.resident_bytes), (0, first.resident_bytes));
    let mut edit = base.clone();
    mark(&mut edit.active_mut().pixels, position(122, 2));
    let overlap = project(gpu, &edit, LOW).stats;
    assert_eq!(overlap.composited_tiles, 1);
    assert_eq!(overlap.resident_bytes, first.resident_bytes + PAGE_BYTES);
    let expected = Pixels::capture(gpu, overlap);
    assert_eq!(expected.changes(Some(&plain)).0, 1);
    let back = project(gpu, base, LOW).stats;
    let restored = Pixels::capture(gpu, back);
    assert_eq!(back.composited_tiles, 1);
    assert_eq!(back.resident_bytes, overlap.resident_bytes);
    assert!(plain.atlas == restored.atlas && plain.screen == restored.screen);
    crate::trim(&mut gpu.renderer);
    let cold = project(gpu, &edit, LOW).stats;
    let check = Pixels::capture(gpu, cold);
    assert!(expected.atlas == check.atlas && expected.screen == check.screen);
}
