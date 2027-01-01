//! Include a repeated 16k plane; use one exact shared image page so the
//! actual directory and weak stamps dominate incremental memory.
use super::*;
use std::{hint::black_box, time::Instant};

#[test]
#[ignore = "synthetic stamp and ordered MDS directory measurements"]
fn ordered_stamp_work() {
    let mut doc = Document::new(16384, 16384, Depth::Sixteen).unwrap();
    let hidden = [901, 179, 617, 0];
    doc.active_mut().pixels.row_mut(0, 0, 16384)[0] = hidden;
    let page = doc.current_plane().tile([0,0]).unwrap().clone();
    for count in [8, 32, 33, 257, 1024, 4096, 16384] {
        let repeats = (65536 / count).min(2048);
        let records = (0..count).map(|i| {
            let block = Block { at: i as u64, stored: 256, raw: 131072, codec: 0, kind: RGBA,
                                digest: [i as u8; 32] };
            ([i % 128, i / 128], block)
        }).collect::<Vec<_>>();
        let mut build = 0;
        let mut get = 0;
        let mut rebind = 0;
        for _ in 0..repeats {
            let start = Instant::now();
            let mut stamp = PageIndex::new(count as usize, BUDGET).unwrap();
            for &(key, block) in black_box(&records) {
                stamp.append(key, (Arc::downgrade(&page), block));
            }
            build += start.elapsed().as_nanos();
            let start = Instant::now();
            let stamp = black_box(stamp);
            let mut cursor = stamp.ordered(records.len());
            for (key, expected) in black_box(&records) {
                let (owner, block) = cursor(key).unwrap();
                assert_eq!(owner.as_ptr(), Arc::as_ptr(&page));
                assert_eq!(block, expected);
            }
            get += start.elapsed().as_nanos();
            let start = Instant::now();
            let next = stamp.rebind(|b| Ok(Block { at: b.at + 1, ..*b })).unwrap();
            rebind += start.elapsed().as_nanos();
            assert_eq!(next.len(), count as usize);
            assert_eq!(next.get(&records.last().unwrap().0).unwrap().1.at, u64::from(count));
        }
        println!("stamp_time {count} {repeats} {build} {get} {rebind}");
    }
    for i in 1..16384 {
        doc.active_mut().pixels.set([i % 128, i / 128], Some(page.clone()));
    }
    let mask = doc.current_plane().clone();
    doc.active_mut().mask = Some(mask);
    let ctx = Context::standalone();
    let root = tempdir().unwrap();
    let path = root.path().join("plane.mds");
    checkpoint(&path, &doc, None, 1, &ctx).unwrap();
    drop((doc, page));
    let start = Instant::now();
    let (mut doc, stamp) = load_for_editing(&path, 64 << 20, &ctx).unwrap();
    let open = start.elapsed().as_micros();
    let mask = doc.active_layer().mask.as_ref().unwrap();
    assert!(mask.same(doc.current_plane()));
    assert_eq!(mask.len(), 16384);
    let page = mask.tile([0,0]).unwrap();
    for (_, tile) in doc.current_plane().iter() { assert!(Arc::ptr_eq(tile, page)); }
    assert_eq!(page_as_pixel(&doc), hidden);
    doc.active_mut().pixels.row_mut(16256, 16256, 16384)[0] = [19, 31, 101, 59327];
    let start = Instant::now();
    let saved = checkpoint(&path, &doc, Some(&stamp), 2, &ctx).unwrap();
    let write = start.elapsed().as_micros();
    assert_eq!(saved.stats.encoded_tiles, 1);
    let start = Instant::now();
    let (again, next) = load_for_editing(&path, 64 << 20, &ctx).unwrap();
    let reopen = start.elapsed().as_micros();
    assert_eq!(next.generation, 2);
    assert_eq!(page_as_pixel(&again), [19, 31, 101, 59327]);
    assert_eq!(again.active_layer().mask.as_ref().unwrap().pixel(16256,16256), hidden);
    println!("stamp_file {open} {write} {reopen}");
}

fn page_as_pixel(doc: &Document) -> [u16;4] {
    doc.current_plane().pixel(16256,16256)
}
