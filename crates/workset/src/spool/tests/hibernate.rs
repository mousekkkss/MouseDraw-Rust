//! Inactive editor with 12 adjacent versions. Measure only parking,
//! then drop the original COW trees and restore every version in reverse.
use super::*;
use std::time::Instant;

fn checksum(doc: &Document) -> u32 {
    let mut sum = crc32fast::Hasher::new();
    for layer in &doc.layers {
        sum.update(&layer.id.to_le_bytes());
        for (at, page) in layer.pixels.iter() {
            sum.update(bytemuck::bytes_of(&at));
            sum.update(bytemuck::cast_slice(page.read_pixels().as_ref()));
        }
    }
    sum.finalize()
}

#[test]
fn adjacent_run_rechecks_incoming_pages_and_never_publishes_a_partial_result() {
    let dir = tempdir().unwrap();
    let spool = Spool::new(dir.path(), 3 << 20).unwrap();
    let ctx = Context::standalone();
    let mut doc = Document::new(512, 512, Depth::Sixteen).unwrap();
    doc.active_mut().pixels = solid(17);
    let before = spool.freeze_history(&doc, None, BYTES, &ctx).unwrap();
    let block = &before.0.pages.0.planes[0][0].1;
    lock(&block.segment.file).set_len(block.offset + 2).unwrap();
    assert!(before.thaw(&ctx).is_err());

    let mut update = doc.clone();
    update.active_mut().pixels.row_mut(163, 0, 164)[0] = [79, 2, 100, 0];
    let pair = [doc, update];
    let used = spool.used_bytes();
    assert!(spool.freeze_run(&pair, Some(&before), BYTES, &ctx).is_err());
    assert_eq!(spool.used_bytes(), used);
    let saved = spool.freeze_run(&pair, Some(&before), 2 * BYTES, &ctx).unwrap();
    assert_eq!(saved.len(), 2);
    let shared = &saved[0].0.pages.0.planes[0][0].1;
    assert!(!Arc::ptr_eq(&block.record, &shared.record));
    assert!(Arc::ptr_eq(&shared.record, &saved[1].0.pages.0.planes[0][0].1.record));
    assert_eq!(saved[1].thaw(&ctx).unwrap().current_plane().pixel(163, 0), [79, 2, 100, 0]);
    assert_eq!(saved[0].thaw(&ctx).unwrap().current_plane().pixel(0, 0)[0], 17);
    // Even the identical directory in a later call must be revalidated.
    lock(&shared.segment.file).set_len(shared.offset + 2).unwrap();
    assert!(saved[1].thaw(&ctx).is_err());
    let repaired = spool.freeze_run(&pair, saved.first(), 2 * BYTES, &ctx).unwrap();
    drop(pair);
    for doc in &repaired {
        assert_eq!(doc.thaw(&ctx).unwrap().current_plane().pixel(0,0)[0], 17);
    }
}

#[test]
#[ignore = "paired hibernation of adjacent editor states"]
fn hibernation_cost() {
    let ctx = Context::standalone();
    const CAP:usize = 128 << 20;
    for mode in 0..4 {
        let dir = tempdir().unwrap();
        let spool = Spool::new(dir.path(), 256 << 20).unwrap();
        let mut doc = Document::new(8192,8192,Depth::Sixteen).unwrap();
        let mut rng = 528941_u32;
        for k in 0..384_u32 {
            let layer = if mode%2 == 0 { 0 } else { k / 8 };
            if layer as usize >= doc.layers.len() {
                doc.layers.push(Layer::empty(layer as u64 + 1, "Plane"));
            }
            let words = (0..PIXELS).map(|i| {
                if mode >= 2 {
                    return [0; 4].map(|_| {
                        rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
                        (rng >> 16) as u16
                    });
                }
                let seed = k as u16 * 31;
                if k%5 == 4 { return [0,0,0,seed]; }
                let x = i as u16%128;
                let v = seed + x * 3 + i as u16 / 1024;
                [seed, x, v, if x < 5 { 0 } else { v.wrapping_mul(7) }]
            }).collect();
            let page = Tile::from_pixels(words).unwrap();
            let page = page.compact_for_memory().unwrap_or(page);
            doc.layers[layer as usize].pixels.set([k%64,k/64],Some(Arc::new(page)));
        }
        let prior = spool.freeze_history(&doc, None, CAP, &ctx).unwrap();
        let mut archive = vec![prior];
        let mut expected = vec![checksum(&doc)];
        let mut elapsed = 0;
        let mut worst = 0;
        for batch in 0..3 {
            let mut group = Vec::new();
            for offset in 0..4 {
                let x = (batch * 4 + offset + 1) * 13;
                doc.active_mut().pixels.row_mut(x,3,x+1)[0] = [31,x as u16,65521,0];
                group.push(doc.clone());
                expected.push(checksum(&doc));
            }
            let before = archive.last().unwrap();
            let start = Instant::now();
            let saved = spool.freeze_run(&group, Some(before), CAP, &ctx).unwrap();
            let us = start.elapsed().as_micros();
            assert_eq!(saved.len(), group.len());
            elapsed += us;
            worst = worst.max(us);
            archive.extend(saved);
        }
        drop(doc);
        let mut restore = 0;
        for (snapshot, &hash) in archive.iter().zip(&expected).rev() {
            let start = Instant::now();
            let doc = snapshot.thaw_with_limit(&ctx, snapshot.restore_bytes()).unwrap();
            restore += start.elapsed().as_micros();
            assert!(Spool::restore_charge(&doc) <= snapshot.restore_bytes());
            assert!(snapshot.thaw_with_limit(&ctx, snapshot.restore_bytes() - 1).is_err());
            assert_eq!(checksum(&doc), hash);
        }
        let digest = crc32fast::hash(bytemuck::cast_slice(&expected));
        let bytes = spool.used_bytes();
        let charge = archive.iter().map(FrozenDocument::restore_bytes).sum::<usize>();
        println!("adjacent_case {mode} {bytes} {charge} {digest} {elapsed} {worst} {restore}");
        drop(archive);
        assert_eq!(spool.used_bytes(), 0);
    }
}
