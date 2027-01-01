//! Refuse only one growth of the old-block to new-block map while moving
//! the second generation. The first generation must already be staged.
use super::*;
use std::{cell::Cell, collections::HashMap};

thread_local! {
    static DENY: Cell<Option<(u8, usize)>> = const { Cell::new(None) };
}

pub(crate) fn request(kind: u8, len: usize) -> usize {
    if DENY.get() == Some((kind, len)) {
        DENY.set(None);
        // Deterministic capacity overflow, not a large allocation.
        usize::MAX
    } else {
        1
    }
}

fn check(kind: u8) {
    // Fill exactly one map allocation with distinct stored pages plus
    // their index. Do not assume a particular hash table growth factor.
    let mut probe = HashMap::<Block, Block>::new();
    probe.try_reserve(1).unwrap();
    let full = probe.capacity();
    assert!((2..128).contains(&full));
    let width = full as u32 * mousedraw_canvas::EDGE;
    let mut original = Document::new(width, 128, Depth::Sixteen).unwrap();
    for i in 0..full - 1 {
        let x = i as u32 * mousedraw_canvas::EDGE;
        original.active_mut().pixels.row_mut(x, 0, width)[0] = [i as u16 + 1, 19, 65529, 0];
    }
    let dir = tempdir().unwrap();
    let path = dir.path().join("repack.mds");
    let ctx = Context::standalone();
    let one = checkpoint(&path, &original, None, 9, &ctx).unwrap().stamp;
    let mut current = original.clone();
    if kind == RGBA {
        current.active_mut().pixels.row_mut(0, 0, width)[0] = [719, 8, 2, 32767];
    } else {
        // One more reference, but all pixel blocks already have locations.
        let tile = original.active_layer().pixels.tile([0, 0]).unwrap().clone();
        current.active_mut().pixels.set([full as u32 - 1, 0], Some(tile));
    }
    let two = checkpoint(&path, &current, Some(&one), 7, &ctx).unwrap();
    assert_eq!(two.stats.encoded_tiles, u64::from(kind == RGBA));
    let before = fs::read(&path).unwrap();
    let versions = history(&path, &ctx).unwrap();
    assert_eq!(versions.len(), 2);
    let budget = compact_reservation(&current, &two.stamp, 2);
    let repack = || compact_with_limit(&path, &two.stamp, 2, budget, &ctx);
    assert_eq!(request(kind, full), 1);
    DENY.set(Some((kind, full)));
    let refused = repack();
    assert!(DENY.take().is_none(), "repack grew the mapping without a checked reservation");
    assert!(matches!(refused, Err(ref message) if message == write::LOW_MEMORY));
    assert_eq!(fs::read(&path).unwrap(), before);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    assert_eq!(stamp(&path).unwrap(), two.stamp);
    let verify = || {
        assert_eq!(history(&path, &ctx).unwrap(), versions);
        assert_same(&original, &load_version(&path, 1, &ctx).unwrap());
        assert_same(&current, &load(&path, &ctx).unwrap().0);
    };
    verify();
    let compacted = repack().unwrap();
    verify();
    let next = checkpoint(&path, &current, Some(&compacted.stamp), 8, &ctx).unwrap();
    assert_eq!(next.stats.encoded_tiles, 0);
    assert_same(&current, &load(&path, &ctx).unwrap().0);
}

#[test]
fn page_mapping_refusal_keeps_both_revisions_and_allows_retry() {
    check(RGBA);
}

#[test]
fn index_mapping_refusal_keeps_both_revisions_and_allows_retry() {
    check(block::INDEX);
}
