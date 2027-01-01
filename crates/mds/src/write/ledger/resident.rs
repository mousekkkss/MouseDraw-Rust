//! A real editing load, including sparse layer and mask indexes. Only the
//! contact plane is blank. Distinct solid RGBA16 pages keep disk and memory
//! bounded while exercising both the persistent and transaction-local tables.
use super::*;
use crate::{Stamp, checkpoint, load_for_editing};
use mousedraw_canvas::{Color, Layer};
use mousedraw_workset::{Priority, Scheduler};

const CAP: usize = 192 << 20;
const PAGES: usize = (127 + 26) * 20;
const RECORDS: usize = PAGES + 127 + 26;
const OLD: Color = [1, 555, 29001, 0];
const NEW: Color = [60111, 63, 438, 49157];

fn page(samples: &mut [Color], color: Color) -> Arc<Tile> {
    samples.fill(color);
    Arc::new(Tile::compact_samples(samples, true).unwrap())
}

fn fixture(samples: &mut [Color]) -> Document {
    let mut d = Document::new(8192, 8192, Depth::Sixteen).unwrap();
    let target = d.layers.pop().unwrap();
    let mut id = 0u16;
    for k in 0..127 {
        let mut layer = Layer::empty(2 + k, "背景");
        layer.visible = k % 9 != 0;
        if k % 5 == 0 {
            layer.mask = Some(Tiles::default());
            layer.mask_enabled = true;
            layer.mask_default = 65535;
        }
        for tiles in std::iter::once(&mut layer.pixels).chain(layer.mask.iter_mut()) {
            for x in 0..20 {
                id += 1;
                let color = if id == 1 { OLD } else { [id, 537, 65529, id * 11] };
                tiles.set([x, k as u32 % 64], Some(page(samples, color)));
            }
        }
        d.layers.push(layer);
    }
    assert_eq!(usize::from(id), PAGES);
    d.layers.push(target);
    d
}

fn observe(stamp: &Stamp, stage: &str, expected: usize) {
    let ledger = stamp.cache.as_ref().unwrap().ledger.lock().unwrap();
    assert_eq!(ledger.len(), expected);
    let width = item_bytes(&*ledger);
    let slots = ledger.capacity();
    eprintln!(
        "mds_resident stage={stage} entries={expected} slots={slots} item_bytes={width} \
         retained_floor={} block_bytes={} rss_kib={:?}",
        width * slots, size_of::<Block>(), rss_kib(),
    );
}

#[test]
#[ignore = "isolated release measurement of 8K 128-layer ledger and byte reuse"]
fn editing_stamp_8k_128() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ledger.mds");
    let ctx = Context::standalone();
    let mut samples = vec![[0; 4]; PIXELS];
    let first = checkpoint(&path, &fixture(&mut samples), None, 1, &ctx).unwrap();
    assert_eq!(first.stats.encoded_tiles, PAGES as u64);
    assert!(first.stamp.len() < 1 << 20);
    observe(&first.stamp, "first", RECORDS);
    drop(first);
    let pool = Scheduler::new(1, 8, CAP).unwrap();
    pool.set_parallel_limits(Some((48 << 20, 1)));
    let open = || {
        let input = path.clone();
        pool.submit(Priority::Interactive, CAP, move |ctx| {
            load_for_editing(input, CAP, ctx)
        }).unwrap().join().unwrap()
    };
    let started = Instant::now();
    let (mut doc, mut stamp) = open();
    let load_us = started.elapsed().as_micros();
    observe(&stamp, "opened", RECORDS);
    assert_eq!(doc.layers.len(), 128);
    assert!(doc.current_plane().is_empty());
    assert_eq!(doc.layers[0].pixels.pixel(0, 0), OLD);
    for revision in [2, 3] {
        // Allocate fresh identities each time. Only content matching can
        // find OLD in the reopened ledger and the second NEW in staging.
        for (x, color) in [OLD, NEW, NEW].into_iter().enumerate() {
            doc.active_mut().pixels.set([x as u32, 0], Some(page(&mut samples, color)));
        }
        let start = Instant::now();
        let next = checkpoint(&path, &doc, Some(&stamp), revision, &ctx).unwrap();
        let save_us = start.elapsed().as_micros();
        let appended = next.stamp.len() - stamp.len();
        let s = next.stats;
        assert_eq!(s.written_bytes, appended + SLOT as u64);
        assert_eq!(s.shared_tiles, PAGES as u64);
        assert_eq!(s.encoded_tiles, u64::from(revision == 2));
        assert_eq!(s.deduplicated_blocks, u64::from(revision == 2));
        assert_eq!(s.encoded_blocks, if revision == 2 { 3 } else { 1 });
        assert_eq!(s.reused_blocks, RECORDS as u64 + if revision == 2 { 1 } else { 4 });
        if revision == 3 {
            assert_eq!(appended, u64::from(next.stamp.head.root.stored));
        }
        eprintln!(
            "mds_resident revision={revision} load_us={load_us} save_us={save_us} \
             reused={} dedup={} encoded_tiles={} appended={appended} written={}",
            s.reused_blocks, s.deduplicated_blocks, s.encoded_tiles, s.written_bytes,
        );
        observe(&next.stamp, "saved", RECORDS + 2);
        stamp = next.stamp;
    }
    drop((doc, stamp));
    let (doc, stamp) = open();
    assert_eq!(stamp.generation, 3);
    observe(&stamp, "reopened", RECORDS + 2);
    assert_eq!(doc.current_plane().pixel(0, 0), OLD);
    assert_eq!(doc.current_plane().pixel(EDGE, 0), NEW);
    assert!(Arc::ptr_eq(doc.current_plane().tile([0, 0]).unwrap(),
        doc.layers[0].pixels.tile([0, 0]).unwrap()));
    assert!(Arc::ptr_eq(doc.current_plane().tile([1, 0]).unwrap(),
        doc.current_plane().tile([2, 0]).unwrap()));
}
