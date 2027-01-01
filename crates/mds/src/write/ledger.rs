//! Compare publication independently of staging and verification. The
//! same assertions and measurements run before and after the handoff.
use super::*;
use crate::Reader;
use mousedraw_canvas::{Depth, EDGE, PIXELS};
use std::{mem::size_of, time::Instant};

mod resident;

// Measure the actual owned entry, not references produced by iter() or
// a hard-coded key/value layout. No table is cloned or consumed.
fn item_bytes<T: IntoIterator>(_: &T) -> usize {
    size_of::<T::Item>()
}

fn rss_kib() -> Option<usize> {
    #[cfg(target_os = "linux")]
    if let Ok(s) = std::fs::read_to_string("/proc/self/status") {
        return s.lines().find_map(|line| {
            line.strip_prefix("VmRSS:")?.split_whitespace().next()?.parse().ok()
        });
    }
    None
}

fn measure(staged: &mut Staged, mode: &str, pages: usize) {
    let before = staged.fresh.capacity();
    let prior = staged.cache.ledger.lock().unwrap().capacity();
    // One index and one root beyond the distinct A16 payloads.
    assert_eq!(staged.fresh.len(), pages + 2);
    assert_eq!(staged.stats.encoded_tiles, pages as u64);
    let sample = staged.fresh.iter().map(|v| &v.0).find(|v| v.kind == ALPHA).unwrap();
    let key = sample.digest;
    let was = std::ptr::from_ref(sample);
    let rss_before = rss_kib();
    let started = Instant::now();
    staged.publish();
    let publish_ns = started.elapsed().as_nanos();
    let rss_after = rss_kib();
    let ledger = staged.cache.ledger.lock().unwrap();
    let retained = ledger.capacity();
    let leftover = staged.fresh.capacity();
    let same_slot = std::ptr::eq(was, &ledger.get(&key).unwrap().0);
    // Capacity is a lower bound on physical buckets. It excludes control
    // bytes, the load-factor gap and allocator metadata. Both maps remain
    // live here, including any empty table retained by drain().
    let item = item_bytes(&*ledger);
    assert_eq!(item, item_bytes(&staged.fresh));
    eprintln!(
        "mds_ledger mode={mode} pages={pages} prior_slots={prior} fresh_slots={before} \
         retained_slots={retained} leftover_slots={leftover} item_bytes={item} \
         post_live_floor={} retained_floor={} same_slot={same_slot} publish_ns={publish_ns} \
         rss_before_kib={rss_before:?} rss_after_kib={rss_after:?}",
        (retained + leftover) * item, retained * item,
    );
    assert!(staged.fresh.is_empty());
    assert_eq!(ledger.len(), pages + 1);
    assert!(retained <= before);
    assert!(!ledger.contains(&staged.head.root.digest));
    assert!(ledger.iter().all(|entry| entry.0.kind != ROOT
        && ledger.get(&entry.0.digest).map(|v| v.0) == Some(entry.0)));
}

#[test]
fn real_stage_first_save_and_reset_publish_only_committed_blocks() {
    let ctx = Context::standalone();
    let mut file = Cursor::new(vec![0; START as usize]);
    let mut previous: Option<(Head, Cache)> = None;
    let mut doc = Document::new(8 * EDGE, EDGE, Depth::Sixteen).unwrap();
    for (round, mode) in [(1, "first"), (2, "reset")] {
        let mut selection = Selection::new(doc.dimensions(), 0);
        for x in 0..8 {
            selection.row_mut(x * EDGE, 0)[0] = (round * 100 + u64::from(x)) as u16;
        }
        doc.selection = Some(selection);
        if let Some((_, cache)) = &previous {
            // Retained capacity after a formerly large project shrank.
            cache.ledger.lock().unwrap().reserve(40_000);
        }
        let at = file.seek(SeekFrom::End(0)).unwrap();
        let capture = Capture {
            version: version(round, round),
            previous: previous.as_ref().map(|(h, _)| *h),
            prior: previous.as_ref().map(|(_, c)| c),
            at,
            cover: Cover::Skip,
            disk: None,
        };
        let mut staged = stage(&mut file, &doc, capture, &ctx).unwrap();
        staged.verify(&mut file, 0, &ctx).unwrap();
        {
            let ledger = staged.cache.ledger.lock().unwrap();
            assert!(staged.fresh.iter().all(|entry| !ledger.contains(&entry.0.digest)));
            if previous.is_some() {
                assert!(!ledger.is_empty() && ledger.capacity() > 3 * 8192);
            } else {
                assert_eq!(ledger.capacity(), 0);
            }
        }
        staged.head.write(&mut file).unwrap();
        measure(&mut staged, mode, 8);
        let reopened = crate::decode(file.get_ref(), &ctx).unwrap();
        assert!(reopened.selection.unwrap().iter().eq(doc.selection.as_ref().unwrap().iter()));
        previous = Some((staged.head, staged.cache));
    }
}

// Drive the same put() / index() / directory() path as stage(), streaming
// the selection one tile at a time instead of retaining up to 2 GiB in
// the source Document. All payloads, offsets and checksums are real.
fn streamed(pages: usize, ctx: &Context) -> (Staged, Cursor<Vec<u8>>) {
    let side = 256;
    let size = [side * EDGE, (pages as u32).div_ceil(side) * EDGE];
    let empty = Document::new(size[0], size[1], Depth::Sixteen).unwrap();
    let shell = encode_embedded(&empty, 1 << 20, ctx).unwrap();
    let mut body = Reader::new(Cursor::new(shell)).unwrap().body;
    let mut file = Cursor::new(vec![0; START as usize]);
    file.set_position(START);
    let mut writer = Writer {
        out: &mut file,
        next: START,
        checked: START,
        disk: None,
        prior: None,
        ctx,
        cache: Cache::default(),
        pending: DigestTable::new(),
        stats: Stats::default(),
        encoder: snap::raw::Encoder::new(),
        packed: Vec::new(),
        visited: 0,
    };
    let mut values = vec![0u16; PIXELS];
    let mut index = Vec::with_capacity(pages * ENTRY);
    for i in 0..pages as u32 {
        writer.pulse().unwrap();
        values.fill(((i + 1) as u16).to_le());
        // A 65536th non-default page cannot be a distinct solid A16.
        if i == u32::from(u16::MAX) {
            values[0] = 7u16.to_le();
        }
        let samples = bytemuck::cast_slice(&values);
        let block = writer.put(ALPHA, samples).unwrap();
        if i == 0 {
            assert_eq!(writer.put(ALPHA, samples).unwrap(), block);
        }
        record(&mut index, [i % side, i / side], block);
    }
    assert_eq!(writer.stats.deduplicated_blocks, 1);
    let plane = writer.index(&index).unwrap();
    body.selection = Some(A16 { base: 0, plane });
    // A weak token, expired just as when the caller drops its snapshot.
    writer.cache.selection = Some((Selection::new(size, 0).token(), plane));
    let version = body.version;
    let bytes = writer.directory(body, false).unwrap();
    let root = writer.put(ROOT, &bytes).unwrap();
    let head = Head { version, root, preview: None, slot: 0 };
    let staged = Staged {
        head,
        cache: writer.cache,
        stats: writer.stats,
        fresh: writer.pending,
    };
    (staged, file)
}

#[test]
#[ignore = "Run in release, once per process, to measure only ledger publication"]
fn publish_memory_tier() {
    let pages = std::env::var("MD_TEST_LEDGER_PAGES")
        .map(|s| s.parse::<usize>().unwrap())
        .unwrap_or(16_384);
    assert!(matches!(pages, 3_000 | 3_072 | 16_000 | 16_384 | 64_000 | 65_536));
    let ctx = Context::standalone();
    let (mut staged, mut file) = streamed(pages, &ctx);
    assert!(file.get_ref().len() < 5 << 20);
    staged.verify(&mut file, 0, &ctx).unwrap();
    staged.head.write(&mut file).unwrap();
    measure(&mut staged, "first", pages);
    let mut reader = Reader::new(file).unwrap();
    let grid = reader.body.grid();
    let plane = reader.body.selection.unwrap().plane;
    let entries = plane.entries(&mut reader.input, grid, ALPHA).unwrap();
    let ledger = staged.cache.ledger.lock().unwrap();
    let index = plane.index.unwrap();
    assert_eq!(ledger.get(&index.digest).map(|entry| entry.0), Some(index));
    assert_eq!(entries.len(), pages);
    for (_, block) in entries {
        assert_eq!(ledger.get(&block.digest).map(|entry| entry.0), Some(block));
    }
}
