//! Measure retained source pages separately from the short-lived readback.
use super::*;
use super::super::super::read_rows;

fn fixture(step: u32, n: u32) -> (Document, Coord, Coord) {
    let origin = [9, 11];
    let size = [n, n-7];
    let trim = step.saturating_sub(1);
    let w = origin[0] + size[0]*step - trim;
    let h = origin[1] + size[1]*step - trim;
    let mut doc = Document::new(w, h, Depth::Sixteen).unwrap();
    doc.layers.push(Layer::empty(2, "Clip"));
    doc.layers.push(Layer::empty(3, "Active"));
    doc.active = 3;
    doc.layers[1].clip = true;
    doc.layers[1].blend = Blend::Multiply;
    doc.layers[1].opacity = 43127;
    doc.layers[0].mask = Some(Tiles::default());
    doc.layers[0].mask_density = 56432;
    for y in 0..h.div_ceil(EDGE) {
        for x in 0..w.div_ceil(EDGE) {
            let key = [x,y];
            for kind in 0..4 {
                let pixels: Vec<_> = (0..PIXELS).map(|j| {
                    let index = j as u32 * 32177 + x*11 + y*31;
                    let a = if index%31 == 0 { 0 } else { index as u16 };
                    let rgb = |shift: u32| ((index >> shift) as u8 as u16) * 257;
                    match kind {
                        0 => [12345, 2017, 53298, a],
                        1 => [rgb(7), rgb(13), rgb(3), 57216],
                        2 => [index as u16, (index >> 1) as u16, rgb(9), 46734],
                        _ => [0, 0, 0, a],
                    }
                }).collect();
                let tile = Arc::new(Tile::compact_samples(&pixels, true).unwrap());
                if kind == 3 {
                    doc.layers[0].mask.as_mut().unwrap().set(key, Some(tile));
                } else {
                    doc.layers[kind].pixels.set(key, Some(tile));
                }
            }
        }
    }
    (doc, origin, size)
}

fn bytes(doc: &Document) -> usize {
    doc.layers.iter().flat_map(|l| std::iter::once(&l.pixels).chain(l.mask.iter()))
        .flat_map(|tiles| tiles.iter()).map(|(_, p)| p.buffer_bytes()).sum()
}

fn profile(step: u32, n: u32, repeat: usize) -> [usize; 2] {
    let (doc, origin, size) = fixture(step, n);
    let grid = Samples::new(origin, size, step, &doc);
    let before = bytes(&doc);
    let read = || (
        read_rows(origin, size, step, &doc, &doc.layers[2].pixels),
        grid.lower(&doc, 2),
    );
    let t = Instant::now();
    let (active, lower) = read();
    let first = t.elapsed().as_nanos();
    let mut elapsed = Vec::new();
    for _ in 0..repeat {
        let t = Instant::now();
        let (a,b) = read();
        elapsed.push(t.elapsed().as_nanos());
        compare(&active,&a);
        compare(&lower,&b);
    }
    let after = bytes(&doc);
    // The independent oracle is outside the timing and retention windows.
    compare(&active, &plane_reference(grid, &doc.layers[2].pixels));
    compare(&lower, &grid.reference(&doc));
    elapsed.sort_unstable();
    let check = active.iter().chain(lower.iter()).flatten()
        .fold(0u64, |v, &c| v.rotate_left(7).wrapping_add(u64::from(c)));
    println!("crop_report {step} {n} {before} {after} {first} {} {check}", elapsed[repeat/2]);
    [before,after]
}

#[test]
#[ignore="steady and first reads from compressed masked tiles"]
fn read_cold_preview_pages() {
    for step in [1,2,4,8,16,64] {
        profile(step, (2048 / step).min(249), 15);
    }
}
#[test]
fn clipped_masked_and_active_preview_pages_never_expand() {
    for step in [1, 2, 7, 16, 128] {
        let [cold, used] = profile(step, (768 / step).clamp(8, 95), 1);
        assert_eq!(used, cold, "retained extra memory at stride {step}");
    }
}
