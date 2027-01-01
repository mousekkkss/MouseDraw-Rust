use super::*;
use mousedraw_canvas::EDGE;
use mousedraw_workset::{Spool, VerifiedThaw};

const ROOM: usize = 32 << 20;
const WIDTH: u32 = 8 * EDGE;

// Unique low-bit RGB under zero alpha. An RGBA8 or premultiplied comparison
// would miss the edits below. Include both a segmented and several flat indexes.
fn plane(start: u16, count: u32) -> Tiles {
    let mut tiles = Tiles::default();
    for i in (0..count).rev() {
        let (x, y) = (i % 8 * EDGE, i / 8 * EDGE);
        tiles.row_mut(x, y, WIDTH)[0] = [start + i as u16, 17, 61009, 0];
    }
    tiles
}

fn layered() -> Document {
    let mut d = Document::new(WIDTH, 9 * EDGE, Depth::Sixteen).unwrap();
    d.active_mut().pixels = plane(100, 65);
    d.active_mut().mask = Some(plane(200, 2));
    let mut other = Layer::empty(2, "hidden");
    other.pixels = plane(300, 1);
    other.visible = false;
    d.layers.push(other);
    d.planes.insert("alpha".into(), plane(400, 1));
    d.planes.insert("zulu".into(), plane(500, 1));
    d
}

fn thaw(dir: &Path, d: Document) -> VerifiedThaw {
    let ctx = Context::standalone();
    let spool = Spool::new(dir, ROOM as u64).unwrap();
    let archive = spool.freeze_owned_history(d, None, ROOM, &ctx).unwrap();
    archive.thaw_verified(&ctx, ROOM).unwrap()
}

fn empty_ledger(s: &Stamp) {
    s.cache.as_ref().unwrap().ledger.lock().unwrap().clear();
}

#[test]
fn verified_roots_refresh_in_place_and_detach_only_the_next_edit() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("layers.mds");
    let ctx = Context::standalone();
    let doc = layered();
    let old = Arc::downgrade(doc.current_plane().tile([0, 0]).unwrap());
    let mut base = checkpoint(&path, &doc, None, 7, &ctx).unwrap().stamp;
    let receipt = thaw(dir.path(), doc);
    assert!(old.upgrade().is_none());
    let held = base.clone();
    assert_eq!(base.rebind(&receipt), 0);
    assert_eq!(held, base);
    drop(held);
    let mut summary = stamp(&path).unwrap();
    assert_eq!(summary.rebind(&receipt), 0);
    assert_eq!(summary, base);
    let ledger = base.cache.as_ref().unwrap().ledger.clone();
    let prior_entries = ledger.lock().unwrap().len();
    // Even the first allocation of a fresh directory would be refused.
    crate::page_index::DENY.with(|v| v.set(Some(0)));
    let rebound = base.rebind(&receipt);
    assert_eq!(crate::page_index::DENY.with(|v| v.take()), Some(0));
    assert_eq!(rebound, 5);
    assert_eq!(base.rebind(&receipt), 0);
    assert_eq!(base, summary);
    assert!(Arc::ptr_eq(&base.cache.as_ref().unwrap().ledger, &ledger));
    assert_eq!(ledger.lock().unwrap().len(), prior_entries);
    let mut d = receipt.into_document();
    let live = Arc::downgrade(d.current_plane().tile([0, 0]).unwrap());
    d.active_mut().pixels.row_mut(0, 8 * EDGE, WIDTH)[0][0] ^= 1;
    empty_ledger(&base);
    let bytes = fs::read(&path).unwrap();
    crate::page_index::DENY.with(|v| v.set(Some(0)));
    let denied = checkpoint(&path, &d, Some(&base), 8, &ctx);
    crate::page_index::DENY.with(|v| v.set(None));
    assert_eq!(denied.unwrap_err(), write::LOW_MEMORY);
    assert_eq!(fs::read(&path).unwrap(), bytes);
    let saved = checkpoint(&path, &d, Some(&base), 8, &ctx).unwrap();
    assert_eq!(saved.stats.shared_planes, 4);
    assert_eq!(saved.stats.shared_tiles, 69);
    assert_eq!(saved.stats.encoded_tiles, 1);
    assert_same(&layered(), &load_version(&path, 1, &ctx).unwrap());
    assert_same(&d, &load(&path, &ctx).unwrap().0);
    drop(d);
    assert!(live.upgrade().is_none());
}

#[test]
fn axis_and_original_directory_both_have_to_match_after_reordering() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("reorder.mds");
    let ctx = Context::standalone();
    let mut doc = layered();
    let mut base = checkpoint(&path, &doc, None, 9, &ctx).unwrap().stamp;
    // Preserve one hidden layer and the final extra, but alter the plane
    // sequence, including inserting a new mask before the original pixels.
    doc.layers.reverse();
    doc.layers[0].mask = Some(plane(600, 1));
    doc.active_mut().pixels.row_mut(0, 0, WIDTH)[0][0] ^= 1;
    doc.active_mut().mask.as_mut().unwrap().row_mut(0, 0, WIDTH)[0][0] ^= 1;
    doc.planes.remove("alpha");
    doc.planes.insert("bravo".into(), plane(700, 1));
    doc.planes.insert("custom".into(), plane(800, 1));
    let receipt = thaw(dir.path(), doc);
    assert_eq!(base.rebind(&receipt), 2);
    empty_ledger(&base);
    let d = receipt.into_document();
    let saved = checkpoint(&path, &d, Some(&base), 9, &ctx).unwrap();
    assert_eq!(saved.stats.shared_planes, 2);
    assert_eq!(saved.stats.shared_tiles, 2);
    assert_eq!(saved.stats.encoded_tiles, 5);
    assert_same(&d, &load(&path, &ctx).unwrap().0);
    assert_same(&layered(), &load_version(&path, 1, &ctx).unwrap());
}

#[test]
fn shared_plane_is_not_mutated_and_split_copy_keeps_its_own_pixels() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("twins.mds");
    let ctx = Context::standalone();
    let mut doc = Document::new(WIDTH, EDGE, Depth::Sixteen).unwrap();
    doc.active_mut().pixels = plane(500, 3);
    let mut duplicate = Layer::empty(2, "copy");
    duplicate.pixels = doc.current_plane().clone();
    doc.layers.push(duplicate);
    let mut base = checkpoint(&path, &doc, None, 8, &ctx).unwrap().stamp;
    let receipt = thaw(dir.path(), doc);
    assert_eq!(base.rebind(&receipt), 0);
    let mut d = receipt.into_document();
    d.layers[0].pixels.row_mut(0, 0, WIDTH)[0][0] = 499;
    assert_eq!(d.layers[1].pixels.pixel(0, 0)[0], 500);
    empty_ledger(&base);
    let saved = checkpoint(&path, &d, Some(&base), 9, &ctx).unwrap();
    assert_eq!(saved.stats.encoded_tiles, 1);
    assert_same(&d, &load(&path, &ctx).unwrap().0);
    assert_eq!(load_version(&path, 1, &ctx).unwrap().current_plane().pixel(0, 0)[0], 500);
}

#[test]
fn independent_document_needs_a_digest_even_at_the_same_revision_and_coordinates() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("different.mds");
    let ctx = Context::standalone();
    let mut base = checkpoint(&path, &layered(), None, 19, &ctx).unwrap().stamp;
    let mut foreign = layered();
    foreign.active_mut().pixels.row_mut(0, 0, WIDTH)[0][0] ^= 1;
    let receipt = thaw(dir.path(), foreign);
    assert_eq!(base.rebind(&receipt), 0);
    empty_ledger(&base);
    let d = receipt.into_document();
    let saved = checkpoint(&path, &d, Some(&base), 19, &ctx).unwrap();
    assert_eq!(saved.stats.shared_tiles, 0);
    assert_eq!(saved.stats.shared_planes, 0);
    assert_eq!(saved.stats.encoded_tiles, 1);
    assert_eq!(saved.stats.encoded_blocks, 3); // one tile, one index and the new root
    assert_same(&d, &load(&path, &ctx).unwrap().0);
    assert_same(&layered(), &load_version(&path, 1, &ctx).unwrap());
}

#[test]
fn reattached_stamp_cannot_override_a_new_external_commit() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("race.mds");
    let ctx = Context::standalone();
    let mut d = Document::new(WIDTH, EDGE, Depth::Sixteen).unwrap();
    d.active_mut().pixels = plane(42, 2);
    let mut sleeping = checkpoint(&path, &d, None, 11, &ctx).unwrap().stamp;
    let receipt = thaw(dir.path(), d);
    let (mut external, read) = load(&path, &ctx).unwrap();
    external.active_mut().pixels.row_mut(0, 0, WIDTH)[0][0] = 222;
    let latest = checkpoint(&path, &external, Some(&read), 11, &ctx).unwrap().stamp;
    let bytes = fs::read(&path).unwrap();
    assert_eq!(sleeping.rebind(&receipt), 1);
    let err = checkpoint(&path, receipt.document(), Some(&sleeping), 12, &ctx).unwrap_err();
    assert_eq!(err, CONFLICT);
    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert_eq!(stamp(&path).unwrap(), latest);
    assert_same(&external, &load(&path, &ctx).unwrap().0);
}
