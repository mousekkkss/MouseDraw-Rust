use super::*;
use crate::codec::HEADER;
use crate::spool::{WriteIndex, Writer};
use mousedraw_canvas::{PIXELS, Tile, Tiles};
use std::sync::Arc;

#[test]
fn isolated_denials_at_292_324_and_580_keep_all_three_history_indexes() {
    // Each input starts at the exact first slot of the next refused
    // 32-record block. The parent and all three indexes already exist.
    let boundaries = [292usize, 324, 580];
    let count = boundaries[2] + FIRST + 1;
    let coord = |n: usize| [(n % 32) as u32, (n / 32) as u32];
    let color = |n: usize| [n as u16 + 1, 32709, 60123, 0];
    let mut pixels = vec![color(0); PIXELS];
    let mut inputs = Vec::new();
    let mut start = 0;
    for end in boundaries.into_iter().chain([count]) {
        let mut plane = Tiles::default();
        for i in start..end {
            pixels.fill(color(i));
            let tile = Tile::compact_samples(&pixels, true).unwrap();
            plane.set(coord(i - start), Some(Arc::new(tile)));
        }
        inputs.push(plane);
        start = end;
    }
    // Exercise aliases retained across all three denials. The byte
    // quota is exact, so a second append cannot be hidden by a refund.
    let mut aliases = Tiles::default();
    for i in 0..boundaries.len() {
        aliases.set(coord(i), inputs[i + 1].tile(coord(0)).cloned());
    }
    inputs.push(aliases);
    let dir = tempfile::tempdir().unwrap();
    let ctx = crate::Context::standalone();
    let bytes = (HEADER + 8) as u64;
    let cap = count as u64 * bytes;
    let disk = crate::Spool::new(dir.path(), cap).unwrap();
    let mut writer = Writer::new(&disk.disk, &ctx, Weak::new(), &inputs);
    writer.history = true;
    writer.index = Some(WriteIndex::for_history(&inputs));
    writer.plane(None).unwrap();
    assert!(writer.index.is_some());
    let mut retained = [false; 3];
    for (i, target) in boundaries.into_iter().enumerate() {
        assert_eq!((writer.directory.pages, writer.created.next_slot()), (target, target));
        assert_eq!((target - FIRST) % WIDTH, 0);
        assert!(writer.created.files[0].segment.records.leaf(target, false).unwrap().get().is_none());
        REFUSE.set(Some((0, 1)));
        writer.plane(None).unwrap();
        assert!(REFUSE.get().is_none());
        assert!(matches!(writer.created.files[0].segment.records.leaf(target, false).unwrap().get(),
            Some(Block::Split(_))));
        retained[i] = writer.index.is_some();
    }
    writer.plane(None).unwrap();
    assert_eq!(writer.created.len(), count);
    if let Some(index) = &writer.index {
        for n in 0..writer.created.len() {
            let block = writer.created.get(n).unwrap();
            let key = block.header.key;
            assert_eq!(index.get(&key).local.get(&key), Some(&(n as u32)));
            let id = block.id();
            assert!(index.get(&id).counted.contains(&id));
        }
        for (p, input) in inputs[..4].iter().enumerate() {
            for (n, (_, tile)) in input.iter().enumerate() {
                let id = Arc::as_ptr(tile) as usize;
                assert_eq!(index.get(&id).aliases.get(&id), Some(&[p as u32, n as u32]));
            }
        }
    }
    let saved = writer.finish().unwrap();
    assert_eq!(disk.used_bytes(), cap);
    assert_eq!(saved.disk_bytes(), cap);
    assert_eq!(saved.page_count(), count + boundaries.len());
    drop(inputs);
    let loaded = saved.decode(&ctx, true, &[], None).unwrap();
    for (i, target) in boundaries.into_iter().enumerate() {
        let block = &saved.0.planes[i + 1][0].1;
        assert_eq!(block.offset, target as u64 * bytes);
        assert!(block.same_record(&saved.0.planes[4][i].1));
        let page = loaded[i + 1].tile(coord(0)).unwrap();
        assert_eq!(page.pixel(PIXELS - 1), color(target));
        assert!(Arc::ptr_eq(page, loaded[4].tile(coord(i)).unwrap()));
    }
    drop(saved);
    assert_eq!(disk.used_bytes(), 0);
    // Verify the optimization only after checking the unmodified writer's
    // disk accounting, identity and round trip through expired witnesses.
    assert_eq!((retained, disk.index_fallbacks()), ([true; 3], 0));
}
