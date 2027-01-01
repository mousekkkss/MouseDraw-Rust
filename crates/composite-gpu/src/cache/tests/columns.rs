use super::*;
use mousedraw_canvas::{PIXELS, SIDE};

#[test]
fn tall_upload_checks_both_margins_and_hidden_colors_in_packed_pages() {
    let blank = Tile::from_pixels(vec![[0; 4]; PIXELS]).unwrap().compact_for_memory().unwrap();
    for (points, columns) in [
        // Middle row reaches the left, right, neither or both edges.
        ([(12, 3), (0, 64), (27, 64), (91, 121), (57, 125)], 0..92),
        ([(87, 3), (95, 64), (127, 64), (19, 121), (37, 125)], 19..128),
        ([(82, 3), (57, 64), (61, 64), (25, 121), (103, 125)], 25..104),
        ([(80, 3), (0, 64), (127, 64), (13, 121), (91, 125)], 0..128),
        // A clean probe, a wide gap and two changes in exactly one column.
        ([(17, 3), (17, 3), (17, 3), (17, 125), (17, 125)], 17..18),
    ] {
        let mut words = vec![[0; 4]; PIXELS];
        for (x, y) in points { words[y * SIDE + x] = [17, 0, 331, 0]; }
        let raw = Tile::from_pixels(words).unwrap();
        let packed = raw.compact_for_memory().unwrap();
        let expected = Some(Upload { rows: 3..126, columns });
        for page in [&raw, &packed] {
            assert_eq!(Upload::changes(&blank, page), expected);
            assert_eq!(Upload::changes(page, &blank), expected);
        }
        assert_eq!(Upload::changes(&raw, &packed), None);
    }
}

#[test]
fn tall_upload_reconstructs_every_word_across_edits_and_slot_reuse() {
    let mut source = SourceCache::default();
    let mut output = OutputCache::default();
    let mut atlas = vec![[4511; 4]; PIXELS];
    let mut scratch = Vec::new();
    let mut transfer = |doc: &Document, expected: &Upload, damage: &Upload| {
        let scene = view(doc);
        let mut pending = output.update(&scene, 1);
        let mut writes = 0;
        source.prepare(&mut pending.dirty, 1, |slot, tile, upload| {
            assert_eq!(slot, 0);
            assert_eq!(&upload, expected);
            let width = upload.columns.len();
            let first = upload.rows.start as usize * SIDE + upload.columns.start as usize;
            let data = tile.rectangle(upload.columns, upload.rows, &mut scratch);
            for (i, row) in data.chunks_exact(width).enumerate() {
                let start = first + i * SIDE;
                atlas[start..start + width].copy_from_slice(row);
            }
            writes += 1;
        });
        assert_eq!((writes, pending.dirty.len()), (1, 1));
        assert_eq!(&pending.dirty[0].damage, damage);
        let tile = doc.current_plane().tile(scene.tiles[0].coord).unwrap();
        assert!(tile.matches_pixels(&atlas), "partial upload left stale source pixels");
        assert!(output.update(&scene, 1).dirty.is_empty());
    };
    let whole = Upload::all();
    let mut doc = Document::new(256, 128, Depth::Sixteen).unwrap();
    doc.active_mut().pixels.row_mut(0, 0, 256)[0] = [451, 7, 271, 65535];
    transfer(&doc, &whole, &whole);

    let first = doc.clone();
    for y in 13..58 {
        doc.active_mut().pixels.row_mut(0, y, 256)[71..83].fill([379, 91, 3, 0]);
    }
    let narrow = Upload { rows: 13..58, columns: 71..83 };
    transfer(&doc, &narrow, &narrow);
    // Only the output is rounded to complete 4x4 reduction cells.
    assert_eq!(narrow.region([0, 0], [256, 128], 4),
               (17 | (3 << 8) | (21 << 16) | (15 << 24), 4 * 12 * 16));

    let held = doc.clone();
    for y in 48..75 {
        doc.active_mut().pixels.row_mut(0, y, 256)[33..38].fill([331, 117, 951, 63712]);
    }
    let second = Upload { rows: 48..75, columns: 33..38 };
    transfer(&doc, &second, &second);
    // An operation change still requires full compositing. The source
    // transfer itself can retain its exact bounds, even on undo.
    let mut undo = held;
    undo.active_mut().opacity = 47377;
    transfer(&undo, &second, &whole);
    drop(undo);
    // Losing the old reference requires a complete replacement even
    // though the original version of this coordinate remains alive.
    transfer(&first, &whole, &whole);
    let mut moved = Document::new(256, 128, Depth::Sixteen).unwrap();
    moved.active_mut().pixels.row_mut(128, 93, 256)[27] = [7, 19, 23, 1];
    transfer(&moved, &whole, &whole);
}
