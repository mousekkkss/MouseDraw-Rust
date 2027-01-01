use super::*;
use crate::{Load, Priority, Scheduler};
use mousedraw_canvas::{blend, Blend, Depth, Layer, PIXELS};
use tempfile::tempdir;

const TINT: [u16; 3] = [331, 32518, 61717];
const KEY: Coord = [11, 7];

fn thaw(request: HistoryRead, free: u32) -> Result<Document, String> {
    let pool = Scheduler::new(1, 4, 80 << 20)?;
    pool.set_parallel_limits(Some((24 << 20, 1)));
    pool.adapt(Load { available_mib: free, ..Load::default() });
    let bytes = request.restore_bytes();
    pool.submit(Priority::Interactive, bytes, move |ctx| request.thaw_with_limit(ctx, bytes))?.join()
}

#[test]
fn only_an_exact_neighbour_can_be_used_after_a_verified_read() {
    let dir = tempdir().unwrap();
    let disk = Spool::new(dir.path(), 4 << 20).unwrap();
    let mut live = Document::new(2048, 2048, Depth::Sixteen).unwrap();
    live.active_mut().mask = Some(Tiles::default());
    live.layers.push(Layer::empty(2, "ink"));
    live.active = 2;
    let blank = Arc::new(Tile::from_pixels(vec![[155, 8291, 32, 0]; PIXELS]).unwrap());
    for i in 0..256 {
        live.active_mut().pixels.set([i % 16, i / 16], Some(blank.clone()));
    }
    let pixels: Vec<_> = (0..PIXELS).map(|i| {
        let value = (i as u16).wrapping_mul(17079);
        [value, !value, value.rotate_left(4), value / 2]
    }).collect();
    let after: Vec<_> = pixels.iter().enumerate().map(|(i, &color)| {
        if i == 0 { return color; }
        let weight = (i as u16).wrapping_mul(24729);
        blend(color, [TINT[0], TINT[1], TINT[2], weight], 65535, Blend::Multiply)
    }).collect();
    let base = Arc::new(Tile::from_pixels(pixels).unwrap());
    live.active_mut().pixels.set(KEY, Some(base.clone()));
    let mut next = live.clone();
    let page = Arc::new(Tile::from_multiply_against(&base, TINT, &after).unwrap());
    let weak = Arc::downgrade(&page);
    next.active_mut().pixels.set(KEY, Some(page));
    let archive = disk.freeze_owned_history(next, None, 64 << 20, &Context::standalone()).unwrap();
    assert!(weak.upgrade().is_none());
    let hints = archive.0.hints.as_ref().unwrap();
    assert_eq!(hints.plane, 2);
    assert_eq!(hints.pages, [(KEY, TINT)]);
    let initial = archive.history_read(&live);
    let charge = initial.restore_bytes();
    assert!(initial.thaw_with_limit(&Context::standalone(), charge - 1).is_err());
    let pending = archive.history_read(&live);
    // Change the live editor after scheduling. Its new image is opaque,
    // so it cannot reconstruct the translucent archived image.
    live.active_mut().pixels.set(KEY,
        Some(Arc::new(Tile::from_pixels(vec![[3, 7, 9, 65535]; PIXELS]).unwrap())));
    let restored = thaw(pending, 256).unwrap();
    let tile = restored.current_plane().tile(KEY).unwrap();
    #[cfg(target_endian = "little")]
    assert_eq!(tile.multiply_tint(), Some(TINT));
    assert!(tile.matches_pixels(&after));
    assert_eq!(restored.layers[1].pixels.pixel(5, 5), [155, 8291, 32, 0]);
    drop(restored);
    let ordinary = thaw(archive.history_read(&live), 192).unwrap();
    let tile = ordinary.current_plane().tile(KEY).unwrap();
    assert_eq!(tile.multiply_tint(), None);
    assert!(tile.matches_pixels(&after));
    drop(ordinary);
    live.active_mut().pixels.set(KEY, Some(base));
    let roomy = thaw(archive.history_read(&live), 1400).unwrap();
    let tile = roomy.current_plane().tile(KEY).unwrap();
    assert!(tile.matches_pixels(&after));
    assert_eq!(tile.multiply_tint(), None);
    drop(roomy);
    let block = &archive.0.pages.0.planes[2].iter().find(|(k, _)| *k == KEY).unwrap().1;
    lock(&block.segment.file).set_len(block.offset + 1).unwrap();
    assert!(thaw(archive.history_read(&live), 224).is_err());
    assert_eq!(live.current_plane().tile(KEY).unwrap().pixel(0), [0, 65535, 0, 0]);
}
