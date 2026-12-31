use super::*;
use crate::{Blend, Depth, Document, Editor, Layer};

#[test]
fn partial_uploads_only_gather_the_requested_rows_and_keep_packed_pages_cold() {
    let data = raw(7);
    let source = Tile::from_pixels(data.clone()).unwrap();
    let packed = source.compact_rows().unwrap();
    let before = packed.buffer_bytes();
    for range in [0..0, 0..1, 0..SIDE, 9..11, 33..58, 126..SIDE, SIDE..SIDE] {
        let want = &data[range.start * SIDE..range.end * SIDE];
        let direct = source.read_rows(range.clone());
        assert!(matches!(direct, Cow::Borrowed(_)));
        assert_eq!(direct.as_ref(), want);
        assert_eq!(packed.read_rows(range).as_ref(), want);
    }
    assert!(matches!(packed.read_rows(13..14), Cow::Borrowed(_)));
    assert!(matches!(packed.read_rows(0..SIDE), Cow::Owned(_)));
    assert_eq!(packed.buffer_bytes(), before);
    let _ = packed.pixels();
    assert!(matches!(packed.read_rows(0..SIDE), Cow::Borrowed(_)));
    assert_eq!(packed.read_rows(6..8).as_ref(), &data[6 * SIDE..8 * SIDE]);
}

#[test]
fn pen_up_packs_exact_runs_with_a_fixed_page_limit_and_no_changes_to_aliases() {
    let mut dirty = BTreeSet::new();
    let mut tiles = Tiles::default();
    for x in 0..36 {
        let mut pixels = vec![[321, 61371, 2, 0]; PIXELS];
        for y in 4..20 {
            pixels[y * SIDE..(y + 1) * SIDE].fill([x as u16, y as u16 / 3, 5, 65433]);
        }
        pixels[39 * SIDE..40 * SIDE].fill([0, 0, 0, 16383]);
        pixels[126 * SIDE + 7] = [9, 0, 0, 0];
        tiles.set([x, 0], Some(Arc::new(Tile::from_pixels(pixels).unwrap())));
        dirty.insert([x, 0]);
    }
    let before = tiles.clone();
    tiles.pack_stroke(&dirty);
    for (key, page) in tiles.iter() {
        let old = before.tile(key).unwrap();
        assert!(old.same_pixels(page));
        assert!(page.same_pixels(old));
        assert_eq!(old.buffer_bytes(), BYTES);
        assert_eq!(page.buffer_bytes() < BYTES / 8, key[0] < 32);
    }
    tiles.row_mut(7, 126, EDGE)[0] = [8, 0, 0, 0];
    assert!(!tiles.tile([0, 0]).unwrap().same_pixels(before.tile([0, 0]).unwrap()));
    assert_eq!(before.pixel(7, 126), [9, 0, 0, 0]);
    // Exactly 64 runs are accepted, 65 decline without retaining a copy.
    for n in [64, 65] {
        let mut data = vec![CLEAR; PIXELS];
        for (y, row) in data.chunks_exact_mut(SIDE).enumerate() {
            row[0][2] = y.min(n - 1) as u16;
        }
        let pack = Rows::pack_runs(&data);
        assert_eq!(pack.is_some(), n == 64);
        if let Some(rows) = pack { assert_eq!(rows.expand().as_ref(), data); }
    }
}

#[test]
fn coverage_follows_writable_and_shared_pages_without_expanding_rows() {
    let opaque = Tile::from_pixels(vec![[41, 5, 120, 65535]; PIXELS]).unwrap();
    let mut tile = opaque.compact_rows().unwrap();
    let bytes = tile.buffer_bytes();
    assert!(tile.is_opaque());
    assert_eq!(tile.buffer_bytes(), bytes);
    tile.writable()[13][3] = 65534;
    assert!(!tile.is_opaque());
    tile.writable()[13][3] = 65535;
    assert!(tile.is_opaque());
    let mut plane = Tiles::default();
    plane.set([0,0], Some(Arc::new(tile)));
    let undo = plane.clone();
    plane.row_mut(1, 25, EDGE)[0][3] = 0;
    assert!(undo.tile([0,0]).unwrap().is_opaque());
    assert!(!plane.tile([0,0]).unwrap().is_opaque());
}

#[test]
fn packed_opaque_source_is_copied_with_its_clip_base_and_erasing_reveals_the_sibling() {
    let mut doc = Document::new(109, 113, Depth::Sixteen).unwrap();
    doc.active_mut().pixels.row_mut(79, 87, 109)[0] = [702, 139, 173, 65535];
    let mut data = raw(11);
    for pixel in &mut data { pixel[3] = 65535; }
    let packed = Arc::new(Tile::from_pixels(data.clone()).unwrap().compact_rows().unwrap());
    let bytes = packed.buffer_bytes();
    let mut cover = Layer::empty(2, "盖色");
    cover.pixels.set([0,0], Some(packed.clone()));
    doc.layers.push(cover);
    let direct = crate::flatten_tile(&doc, [0,0], false);
    for y in 0..SIDE {
        for x in 0..SIDE {
            let i = y * SIDE + x;
            assert_eq!(direct[i], if x < 109 && y < 113 { data[i] } else { CLEAR });
        }
    }
    let mut clip = Layer::empty(3, "剪贴");
    clip.clip = true;
    clip.pixels.row_mut(79,87,109)[0] = [65535,0,0,32768];
    doc.layers.push(clip);
    let check = |doc: &Document| {
        let image = crate::flatten_tile(doc, [0,0], false);
        assert_eq!(image[offset(79,87)], crate::sample(doc,79,87,false));
        image[offset(79,87)]
    };
    assert_ne!(check(&doc), direct[offset(79,87)]);
    doc.layers[1].pixels.row_mut(79,87,109)[0][3] = 0;
    assert_eq!(check(&doc), [702,139,173,65535]);
    assert_eq!(packed.buffer_bytes(), bytes);
}

#[test]
fn compositing_revealed_layers_keeps_only_their_distinct_rows() {
    let mut doc = Document::new(EDGE, EDGE, Depth::Sixteen).unwrap();
    for id in 2..18 {
        let mut layer = Layer::empty(id, "色块");
        layer.pixels.set([0,0], Some(Arc::new(page(id as usize))));
        doc.layers.push(layer);
    }
    let resident = |d: &Document| d.layers.iter().skip(1)
        .map(|l| l.pixels.tile([0,0]).unwrap().buffer_bytes()).sum::<usize>();
    let before = resident(&doc);
    let image = crate::flatten_tile(&doc, [0,0], false);
    for [x,y] in [[0,0], [1,2], [63,72], [70,127], [127,127]] {
        assert_eq!(image[offset(x,y)], crate::sample(&doc, x,y,false));
    }
    assert_eq!(resident(&doc), before);
}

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

#[test]
fn flat_and_indexed_readers_agree_without_pinning_an_expansion() {
    let source = raw(43);
    let plain = Tile::from_pixels(source.clone()).unwrap();
    let packed = plain.compact_rows().unwrap();
    let retained = packed.buffer_bytes();
    assert_eq!(plain.contiguous_pixels(), Some(source.as_slice()));
    assert!(packed.contiguous_pixels().is_none());
    for page in [&plain, &packed] {
        assert_eq!(page.rows().len(), SIDE);
        assert!(page.rows().eq(source.chunks_exact(SIDE)));
        assert!(page.matches_pixels(&source));
        assert!(!page.matches_pixels(&source[..source.len()-1]));
        let mut other = source.clone();
        other[PIXELS - 1][3] ^= 1;
        assert!(!page.matches_pixels(&other));
        other[PIXELS - 1][3] ^= 1;
        let hidden = other.iter_mut().find(|p| p[3] == 0).unwrap();
        hidden[1] ^= 1;
        assert!(!page.matches_pixels(&other));
        for (i, &expected) in source.iter().enumerate() {
            assert_eq!(page.pixel(i), expected);
        }
    }
    assert!(packed.contiguous_pixels().is_none());
    assert_eq!(packed.buffer_bytes(), retained);
    let flat = packed.pixels();
    assert!(std::ptr::eq(packed.contiguous_pixels().unwrap(), flat));
    assert!(packed.matches_pixels(&source));
}
