//! Handoff-specific guards, separate from the cross-version measurements.
use super::*;
use mousedraw_canvas::{Depth, EDGE};
use std::sync::atomic::{AtomicBool, Ordering};

fn document() -> Document {
    let mut doc = Document::new(8 * EDGE, EDGE, Depth::Sixteen).unwrap();
    for x in 0..8 {
        doc.active_mut().pixels.row_mut(x * EDGE, 0, 8 * EDGE)[0] =
            [x as u16 + 1, 65531, 47, 0];
    }
    doc
}

fn checked() -> Staged {
    let ctx = Context::standalone();
    let mut file = Cursor::new(Vec::new());
    let capture = Capture {
        at: START, previous: None, prior: None, cover: Cover::Skip,
        version: version(1, 1), disk: None,
    };
    let staged = stage(&mut file, &document(), capture, &ctx).unwrap();
    staged.verify(&mut file, START, &ctx).unwrap();
    assert_eq!(staged.fresh.len(), 10);
    staged
}

// Stand-ins for prior history entries and exceptional staging directories.
// These are never read as project data or passed to file operations.
fn entry(i: u64, kind: u8) -> Block {
    Block {
        kind, at: START + i * 8, raw: 8, stored: 8, codec: 0,
        digest: digest(kind, &i.to_le_bytes()),
    }
}

// Digest equality is sufficient for lookup, never for validating the
// published location, codec, kind and length of each recorded entry.
fn assert_same(actual: &DigestTable, expected: &DigestTable) {
    assert_eq!(actual.len(), expected.len());
    for DigestBlock(block) in expected {
        assert_eq!(actual.get(&block.digest).map(|v| &v.0), Some(block));
    }
}

#[test]
fn the_last_published_location_replaces_only_the_exact_digest() {
    assert_eq!(size_of::<DigestBlock>(), size_of::<Block>());
    let mut staged = checked();
    let current = staged.fresh.iter().find(|v| v.0.kind == RGBA).unwrap().0;
    let previous = Block { at: current.at + 8, ..current };
    let mut unrelated = previous;
    unrelated.digest[31] ^= 1;
    let handle = staged.cache.ledger.clone();
    {
        let mut ledger = handle.lock().unwrap();
        ledger.replace(DigestBlock(previous));
        ledger.replace(DigestBlock(unrelated));
        assert_eq!(ledger.len(), 2);
        assert_eq!(ledger.get(&current.digest).unwrap().0, previous);
    }
    let count = staged.fresh.len();
    staged.publish();
    let ledger = handle.lock().unwrap();
    // One root excluded, one existing digest replaced, one distinct
    // digest preserved. Compare locations, not just key equality.
    assert_eq!(ledger.len(), count);
    assert_eq!(ledger.get(&current.digest).unwrap().0, current);
    assert_eq!(ledger.get(&unrelated.digest).unwrap().0, unrelated);
    assert!(!ledger.contains(&staged.head.root.digest));
}

#[test]
fn first_and_both_reset_conditions_leave_no_duplicate_table() {
    for reset in ["first", "entries", "buckets"] {
        let mut staged = checked();
        let handle = staged.cache.ledger.clone();
        {
            let mut ledger = handle.lock().unwrap();
            match reset {
                "entries" => {
                    for i in 0..8192 {
                        let b = entry(i, BLOB);
                        ledger.replace(DigestBlock(b));
                    }
                    assert!(ledger.capacity() <= 3 * 8192);
                }
                "buckets" => ledger.reserve(40_000),
                _ => assert_eq!(ledger.capacity(), 0),
            }
        }
        let mut expected = staged.fresh.clone();
        assert_eq!(expected.take(&staged.head.root.digest).map(|v| v.0), Some(staged.head.root));
        let before = staged.fresh.capacity();
        staged.publish();
        let ledger = handle.lock().unwrap();
        assert_same(&ledger, &expected);
        assert_eq!(staged.fresh.capacity(), 0);
        assert!(ledger.capacity() <= before);
    }
}

#[test]
fn abnormal_root_or_excess_reservation_preserves_the_bounded_filtered_path() {
    for case in ["extra", "missing", "location", "key", "sparse", "nonempty"] {
        let mut staged = checked();
        let root = staged.head.root;
        let prior = entry(71, BLOB);
        match case {
            "extra" => {
                let extra = entry(43, ROOT);
                staged.fresh.replace(DigestBlock(extra));
            }
            "missing" => { staged.fresh.remove(&root.digest); }
            "location" => {
                staged.fresh.replace(DigestBlock(Block { at: root.at + 1, ..root }));
            }
            "key" => {
                staged.fresh.remove(&root.digest);
                // The key now lives inside the block. Keep the root at
                // the same location, but give it an unrelated digest.
                staged.fresh.replace(DigestBlock(Block { digest: entry(43, ROOT).digest, ..root }));
            }
            "sparse" => staged.fresh.reserve(40_000),
            "nonempty" => {
                staged.cache.ledger.lock().unwrap().replace(DigestBlock(prior));
            }
            _ => unreachable!(),
        }
        let mut expected = staged.fresh.clone();
        expected.retain(|b| b.0.kind != ROOT);
        if case == "nonempty" {
            expected.replace(DigestBlock(prior));
        }
        staged.publish();
        let ledger = staged.cache.ledger.lock().unwrap();
        assert_same(&ledger, &expected);
        assert!(ledger.capacity() < 64, "{case}");
        assert!(staged.fresh.capacity() > 0, "{case}");
    }
    let mut staged = checked();
    for i in 0..10_000 {
        let b = entry(i, BLOB);
        staged.fresh.replace(DigestBlock(b));
    }
    staged.publish();
    let ledger = staged.cache.ledger.lock().unwrap();
    assert_eq!(ledger.len(), 8192);
    assert!(!ledger.iter().any(|entry| entry.0.kind == ROOT));
}

#[test]
fn cancelled_edit_does_not_publish_and_later_revert_reuses_the_first_revision() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history.mds");
    let ctx = Context::standalone();
    let mut doc = document();
    let first = crate::checkpoint(&path, &doc, None, 1, &ctx).unwrap().stamp;
    let original = doc.active_layer().pixels.pixel(0, 0);
    let changed = [31, 593, 48_961, 0];
    doc.active_mut().pixels.row_mut(0, 0, 8 * EDGE)[0] = changed;
    let ledger = first.cache.as_ref().unwrap().ledger.clone();
    let prior = ledger.lock().unwrap().clone();
    let stop = Arc::new(AtomicBool::new(false));
    let job = Context::from_stop(stop.clone());
    let mut delta = Cursor::new(Vec::new());
    let capture = Capture {
        at: first.len(), previous: Some(first.head), prior: first.cache.as_deref(),
        cover: Cover::Skip, version: version(2, 2), disk: None,
    };
    let staged = stage(&mut delta, &doc, capture, &job).unwrap();
    stop.store(true, Ordering::Release);
    assert!(staged.verify(&mut delta, first.len(), &job).is_err());
    drop(staged);
    assert_same(&ledger.lock().unwrap(), &prior);
    assert_eq!(crate::stamp(&path).unwrap(), first);
    let second = crate::checkpoint(&path, &doc, Some(&first), 2, &ctx).unwrap();
    assert_eq!(second.stats.encoded_tiles, 1);
    assert!(Arc::ptr_eq(&ledger, &second.stamp.cache.as_ref().unwrap().ledger));
    doc.active_mut().pixels.row_mut(0, 0, 8 * EDGE)[0] = original;
    let third = crate::checkpoint(&path, &doc, Some(&second.stamp), 3, &ctx).unwrap();
    assert_eq!(third.stats.encoded_tiles, 0);
    assert!(third.stats.reused_blocks >= 9);
    crate::compact(&path, &third.stamp, 3, &ctx).unwrap();
    for (revision, pixel) in [(1, original), (2, changed), (3, original)] {
        let d = crate::load_version(&path, revision, &ctx).unwrap();
        assert_eq!(d.active_layer().pixels.pixel(0, 0), pixel);
    }
    let recovered = crate::recover(&path, &ctx).unwrap();
    assert!(recovered.warnings.is_empty());
    assert_eq!(recovered.doc.active_layer().pixels.pixel(0, 0), original);
}
