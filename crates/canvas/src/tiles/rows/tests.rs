use super::*;
use crate::{Blend, Depth, Document, Editor, Layer};

fn raw(rows: usize) -> Vec<Color> {
    (0..PIXELS).map(|i| {
        let y = i / SIDE % rows;
        let x = i % SIDE;
        [x as u16 * 9, y as u16 * 473, 0xff16 ^ (y as u16), if x % 7 != 0 { 0 } else { 3197 }]
    }).collect()
}

fn page(rows: usize) -> Tile {
    Tile::from_pixels(raw(rows)).unwrap().compact_rows().unwrap()
}

#[test]
fn identical_rows_are_indexed_without_discarding_hidden_rgb_or_mask_bits() {
    for n in [1, 7, 13, 64] {
        let values = raw(n);
        let tile = Arc::new(page(n));
        let cost = tile.buffer_bytes();
        assert!(cost < BYTES * 3 / 4);
        assert_eq!(&*tile.read_pixels(), values);
        assert!(!tile.is_empty() && tile.compact_rows().is_none());
        let mut plane = Tiles::default();
        plane.set([1, 1], Some(tile.clone()));
        for y in 0..SIDE {
            for x in 0..SIDE {
                let i = y * SIDE + x;
                let (cx, cy) = (x as u32 + EDGE, y as u32 + EDGE);
                assert_eq!(plane.pixel(cx, cy), values[i]);
                assert_eq!(plane.row(cx, cy, 256), &values[i..(y+1)*SIDE]);
            }
        }
        for start in [0, 127, 141, 8114] {
            assert_eq!(tile.span(start, 1), &values[start..start+1]);
        }
        assert_eq!(tile.buffer_bytes(), cost);
        let mut copy = plane.clone();
        copy.row_mut(135, 155, 256)[0] = [3167; 4];
        assert_eq!(plane.pixel(135, 155), values[27*SIDE + 7]);
        assert_eq!(copy.pixel(135, 155), [3167; 4]);
        assert_eq!(tile.buffer_bytes(), cost);
        assert_eq!(tile.pixels(), values);
        assert_eq!(tile.span(122, 210), &values[122..332]);
        assert_eq!(tile.buffer_bytes(), cost + BYTES);
    }
    assert!(Tile::from_pixels(raw(65)).unwrap().compact_rows().is_none());
    let blank = Tile::default().compact_rows().unwrap();
    assert!(blank.is_empty());
}

#[test]
fn exclusive_edits_thaw_a_single_tile_once_and_never_reuse_a_shared_row_for_writes() {
    for pin in [true, false] {
        let mut t = Tiles::default();
        let compact = page(1);
        if pin { assert_eq!(compact.pixels(), raw(1)); }
        t.set([0, 0], Some(Arc::new(compact)));
        t.row_mut(7, 11, EDGE)[1] = [242; 4];
        assert_eq!(t.pixel(8, 10), [72, 0, 0xff16, 0]);
        assert_eq!(t.pixel(8, 11), [242; 4]);
        assert_eq!(t.pixel(8, 12), [72, 0, 0xff16, 0]);
        assert_eq!(t.tile([0,0]).unwrap().buffer_bytes(), BYTES);
    }
}

#[test]
fn revealed_mask_and_source_match_the_original_at_edges_and_on_undo() {
    for depth in [Depth::Eight, Depth::Sixteen] {
        let mut d = Document::new(201, 99, depth).unwrap();
        let mut l = Layer::empty(3, "Test");
        l.blend = Blend::Normal;
        l.mask = Some(Tiles::default());
        for k in [[0,0], [1,0]] {
            l.pixels.set(k, Some(Arc::new(Tile::from_pixels(raw(11)).unwrap())));
            l.mask.as_mut().unwrap().set(k, Some(Arc::new(Tile::from_pixels(raw(12)).unwrap())));
        }
        d.layers.push(l);
        let mut cold = d.clone();
        let last = cold.layers.last_mut().unwrap();
        last.visible = false;
        for t in [&mut last.pixels, last.mask.as_mut().unwrap()] {
            for k in [[0,0], [1,0]] {
                let v = t.tile(k).unwrap().compact_rows().unwrap();
                t.set(k, Some(Arc::new(v)));
            }
        }
        let mut e = Editor::new(cold);
        e.edit("Show", |d| { d.layers[1].visible = true; Ok(()) }).unwrap();
        for p in [[0,0], [1,0]] {
            assert_eq!(crate::flatten_tile(e.doc(), p, false), crate::flatten_tile(&d, p, false));
        }
        assert!(e.undo() && !e.doc().layers[1].visible);
        assert!(e.redo() && e.doc().layers[1].visible);
        assert!(e.activate(3));
        assert!(e.edit_mask(true));
        assert_eq!(e.doc().current_plane().pixel(132,61), d.layers[1].mask.as_ref().unwrap().pixel(132,61));
    }
}

#[test]
#[ignore = "release-only cold tile comparison"]
fn synthetic_descriptors_hidden_rows() {
    use std::time::Instant;
    for n in [1, 8, 32, 64, 128] {
        let full = Tile::from_pixels(raw(n)).unwrap();
        let start = Instant::now();
        let candidates: Vec<_> = (0..128).map(|_| {
            std::hint::black_box(&full).compact_rows()
        }).collect();
        let pack = start.elapsed().as_nanos() / 128;
        let packed = candidates[0].as_ref().unwrap_or(&full);
        let before = packed.buffer_bytes();
        let mut samples = [Vec::new(), Vec::new()];
        for round in 0..160 {
            for cold in [round % 2 == 0, round % 2 != 0] {
                let tile = std::hint::black_box(if cold {packed} else {&full});
                let t = Instant::now();
                let mut check = 0u32;
                for y in 0..SIDE {
                    let row = tile.row(y);
                    check += row[(y * 47 + round) % SIDE][1] as u32;
                }
                let elapsed = t.elapsed().as_nanos();
                assert_eq!(check, (0..SIDE).map(|y| (y % n * 473) as u32).sum::<u32>());
                samples[usize::from(cold)].push(elapsed);
            }
        }
        for sample in &mut samples { sample.sort_unstable(); }
        for candidate in &candidates {
            assert_eq!(candidate.is_some(), n <= 64);
            assert_eq!(candidate.as_ref().unwrap_or(&full).read_pixels().as_ref(), full.pixels());
        }
        assert_eq!(before, packed.buffer_bytes());
        println!(
            "measurement cold_rows unique={n} pages=128 raw_bytes={} after_bytes={} ns_per_pack={pack} samples=160 raw_p95_ns={} cold_p95_ns={}",
            BYTES * 128, before * 128, samples[0][151], samples[1][151]
        );
    }
}
