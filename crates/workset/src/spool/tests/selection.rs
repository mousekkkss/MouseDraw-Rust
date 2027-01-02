//! Exercise the actual cold selection archive, never a simulated page cache.
use super::*;
use std::{cell::Cell, sync::atomic::AtomicBool};

#[cfg(target_os = "linux")]
mod cost;
mod cache;
mod identity;
mod live;

const BASE: u16 = 17;
const SMALL: u32 = 1024;
const MODES: [&str; 6] = ["repeat", "four", "unique", "split", "pixel", "invert"];

#[derive(Clone, Copy, Default, Debug)]
struct Counts {
    captures: usize,
    decodes: usize,
    reads: usize,
    writes: usize,
    read_bytes: u64,
    written: u64,
}

thread_local! {
    static PROBE: Cell<Option<Counts>> = const { Cell::new(None) };
    static STOP_ON_IO: Cell<Option<Arc<AtomicBool>>> = const { Cell::new(None) };
}

fn count<R>(f: impl FnOnce() -> R) -> (Counts, R) {
    assert!(PROBE.replace(Some(Counts::default())).is_none());
    let result = f();
    (PROBE.take().unwrap(), result)
}

pub(in crate::spool) fn capture() {
    if let Some(mut c) = PROBE.get() {
        c.captures += 1;
        PROBE.set(Some(c));
    }
}

pub(in crate::spool) fn decoding() {
    if let Some(mut c) = PROBE.get() {
        c.decodes += 1;
        PROBE.set(Some(c));
    }
}

fn io(header: Header, write: bool) {
    if header.key.kind != Kind::Selection { return; }
    if let Some(mut c) = PROBE.get() {
        if write {
            c.writes += 1;
            c.written += header.bytes();
        } else {
            c.reads += 1;
            c.read_bytes += header.bytes();
        }
        PROBE.set(Some(c));
    }
    if let Some(stop) = STOP_ON_IO.take() {
        stop.store(true, Ordering::Release);
    }
}

pub(in crate::spool) fn append(header: Header) { io(header, true); }
pub(in crate::spool) fn read(header: Header) { io(header, false); }

fn stop_on_first_io() -> Context {
    let flag = Arc::new(AtomicBool::new(false));
    STOP_ON_IO.set(Some(Arc::clone(&flag)));
    Context::from_stop(flag)
}

fn pages(edge: u32) -> usize { ((edge / EDGE - 2) as usize).pow(2) }

fn distinct(edge: u32, mode: &str) -> usize {
    match mode {
        "four" => 4,
        "pixel" => 2,
        "unique" => pages(edge),
        _ => 1,
    }
}

fn fixture(edge: u32, mode: &str) -> Document {
    let mut doc = Document::new(edge, edge, Depth::Sixteen).unwrap();
    let mut mask = Selection::new([edge; 2], BASE);
    let mut slots = [const { None }; 4];
    for x in 1..edge / EDGE - 1 {
        for y in 1..edge / EDGE - 1 {
            let slot = if mode == "four" { (x + y) % 4 } else { 0 };
            let code = if mode == "unique" { x + y * 128 } else { slot };
            let make = || {
                let mut words = vec![19_121 + code as u16; PIXELS];
                words[0] = u16::MAX;
                words[PIXELS - 1] = 0;
                Arc::new(SelectionPage::new(words).unwrap())
            };
            let page = match mode {
                "unique" | "split" => make(),
                _ => Arc::clone(slots[slot as usize].get_or_insert_with(make)),
            };
            mask.set_shared_page([x, y], page).unwrap();
        }
    }
    match mode {
        "pixel" => mask.row_mut(2 * EDGE + 1, 2 * EDGE)[0] = 31_337,
        "invert" => mask.invert(),
        _ => {}
    }
    doc.selection = Some(mask);
    doc
}

// Reconstruct the expected words independently of the live and archived handles.
fn check(doc: &Document, edge: u32, mode: &str) -> u32 {
    let mask = doc.selection.as_ref().unwrap();
    assert_eq!(mask.size(), [edge; 2]);
    assert_eq!(mask.base(), if mode == "invert" { !BASE } else { BASE });
    assert_eq!(mask.bytes(), pages(edge) * PIXELS * 2);
    assert_eq!(mask.value(0, 0), mask.base());
    let mut crc = crc32fast::Hasher::new();
    crc.update(&mask.base().to_le_bytes());
    let mut expected = vec![0; PIXELS];
    for (pos @ [x, y], words) in mask.iter() {
        assert!(pos.iter().all(|v| (1..edge / EDGE - 1).contains(v)));
        let code = match mode {
            "four" => (x + y) % 4,
            "unique" => x + y * 128,
            _ => 0,
        };
        expected.fill(19_121 + code as u16);
        expected[0] = u16::MAX;
        expected[PIXELS - 1] = 0;
        if mode == "pixel" && pos == [2, 2] { expected[1] = 31_337; }
        if mode == "invert" { for a in &mut expected { *a = !*a; } }
        assert!(words == expected.as_slice(), "wrong {mode} coverage at {pos:?}");
        crc.update(bytemuck::cast_slice(&pos));
        crc.update(bytemuck::cast_slice(words));
    }
    crc.finalize()
}

fn physical(doc: &Document) -> usize {
    doc.selection.as_ref().unwrap().shared_pages()
        .map(|(_, p)| Arc::as_ptr(p)).collect::<HashSet<_>>().len()
}

#[test]
fn a16_aliases_preserve_every_word_logical_charge_and_live_cow() {
    let ctx = Context::standalone();
    for mode in MODES {
        let tmp = tempdir().unwrap();
        let spool = Spool::new(tmp.path(), 1 << 20).unwrap();
        let mut doc = fixture(SMALL, mode);
        let n = distinct(SMALL, mode);
        let bytes = pages(SMALL) * PIXELS * 2;
        let inputs = if matches!(mode, "split" | "invert") { pages(SMALL) } else { n };
        assert_eq!(physical(&doc), inputs);
        let weak = Arc::downgrade(doc.selection.as_ref().unwrap().shared_pages().next().unwrap().1);
        let crc = check(&doc, SMALL, mode);
        assert!(spool.freeze_history(&doc, None, bytes - 1, &ctx).is_err());
        let (writes, frozen) = count(|| spool.freeze_history(&doc, None, bytes, &ctx).unwrap());
        assert_eq!(writes.writes, n);
        assert_eq!(writes.written, spool.used_bytes());
        assert_eq!(writes.written, frozen.disk_bytes());
        assert!(writes.read_bytes >= writes.written);
        assert_eq!(frozen.page_count(), pages(SMALL));
        assert_eq!(frozen.raw_bytes(), bytes);
        assert_eq!(frozen.restore_bytes(), bytes);
        let (short, result) = count(|| frozen.history_read(&doc).thaw_with_limit(&ctx, bytes - 1));
        assert!(matches!(result, Err(e) if e == NO_MEMORY));
        assert_eq!(short.reads, 0);
        let pending = frozen.history_read(&doc);
        assert_eq!(pending.restore_bytes(), bytes);
        doc.selection.as_mut().unwrap().row_mut(EDGE + 1, EDGE)[0] ^= 1;
        let prior = pending.thaw_with_limit(&ctx, bytes).unwrap();
        assert_eq!(check(&prior, SMALL, mode), crc);
        let changed = spool.freeze_history(&doc, Some(&frozen), bytes, &ctx).unwrap();
        let edited = changed.thaw(&ctx).unwrap();
        let at = |d: &Document| d.selection.as_ref().unwrap().value(EDGE + 1, EDGE);
        assert_eq!(at(&prior) ^ 1, at(&edited));
        assert_eq!(at(&doc), at(&edited));
        assert_eq!(check(&frozen.history_read(&doc).thaw_with_limit(&ctx, bytes).unwrap(),
            SMALL, mode), crc);
        drop((doc, prior, edited, changed));
        assert!(weak.upgrade().is_none());
        let cold = frozen.thaw(&ctx).unwrap();
        assert_eq!(physical(&cold), n);
        assert_eq!(check(&cold, SMALL, mode), crc);
        drop(frozen);
        assert_eq!(spool.used_bytes(), 0);
        assert_eq!(check(&cold, SMALL, mode), crc);
    }
}

#[test]
fn a16_cancel_in_io_and_retry_never_publish_part_of_the_selection() {
    let tmp = tempdir().unwrap();
    let spool = Spool::new(tmp.path(), 1 << 20).unwrap();
    let doc = fixture(SMALL, "four");
    let cap = Spool::restore_charge(&doc);
    let cancel = stop_on_first_io();
    let (io, result) = count(|| spool.freeze_history(&doc, None, cap, &cancel));
    assert!(result.is_err() && cancel.cancelled());
    assert_eq!(io.writes, 1);
    assert_eq!(spool.used_bytes(), 0);
    assert!(lock(&spool.disk.blocks).is_empty());
    let ctx = Context::standalone();
    let frozen = spool.freeze_history(&doc, None, cap, &ctx).unwrap();
    let cancel = stop_on_first_io();
    let (io, result) = count(|| frozen.history_read(&doc).thaw_with_limit(&cancel, cap));
    assert!(result.is_err() && cancel.cancelled());
    assert_eq!(io.reads, 1);
    let restored = frozen.history_read(&doc).thaw_with_limit(&ctx, cap).unwrap();
    assert_eq!(check(&doc, SMALL, "four"), check(&restored, SMALL, "four"));
    assert_eq!(spool.used_bytes(), frozen.disk_bytes());
}

#[test]
fn a16_live_alias_and_prior_cannot_hide_damaged_interleaved_record() {
    let tmp = tempdir().unwrap();
    let spool = Spool::new(tmp.path(), 1 << 20).unwrap();
    let doc = fixture(SMALL, "four");
    let cap = Spool::restore_charge(&doc);
    let ctx = Context::standalone();
    let frozen = spool.freeze_history(&doc, None, cap, &ctx).unwrap();
    let good = frozen.history_read(&doc).thaw_with_limit(&ctx, cap).unwrap();
    let stored = &frozen.0.pages.0.selection.iter().max_by_key(|(_, b)| b.offset).unwrap().1;
    lock(&stored.segment.file).set_len(stored.offset + HEADER as u64).unwrap();
    assert!(frozen.history_read(&doc).thaw_with_limit(&ctx, cap).is_err());
    assert!(frozen.thaw(&ctx).is_err());
    spool.set_limit(spool.used_bytes());
    assert!(matches!(spool.freeze_history(&doc, Some(&frozen), cap, &ctx), Err(e) if e == FULL));
    spool.set_limit(1 << 20);
    let (fresh, fixed) = count(|| spool.freeze_history(&doc, Some(&frozen), cap, &ctx).unwrap());
    assert_eq!(fresh.writes, 1);
    let restored = fixed.thaw(&ctx).unwrap();
    assert_eq!(check(&good, SMALL, "four"), check(&restored, SMALL, "four"));
    assert!(frozen.thaw(&ctx).is_err());
    drop((fixed, frozen));
    assert_eq!(spool.used_bytes(), 0);
}

#[test]
fn a16_explicit_default_page_is_trimmed_and_base_never_follows_an_alias() {
    let tmp = tempdir().unwrap();
    let spool = Spool::new(tmp.path(), 1 << 20).unwrap();
    let ctx = Context::standalone();
    let mut doc = fixture(SMALL, "repeat");
    let mut other = Selection::new(doc.dimensions(), !BASE);
    let source = doc.selection.as_mut().unwrap();
    for (coord, page) in source.shared_pages() {
        other.set_shared_page(coord, Arc::clone(page)).unwrap();
    }
    let bytes = source.bytes();
    // A stroke may have populated an explicit page without changing its values.
    source.row_mut(0, 0)[0] = BASE;
    let charged = bytes + PIXELS * 2;
    let before = spool.freeze_history(&doc, None, charged, &ctx).unwrap();
    let read = before.history_read(&doc);
    assert_eq!(read.restore_bytes(), charged);
    let restored = read.thaw_with_limit(&ctx, charged).unwrap();
    assert_eq!(restored.selection.as_ref().unwrap().bytes(), bytes);
    assert_eq!(doc.selection.as_ref().unwrap().bytes(), charged);
    check(&restored, SMALL, "repeat");
    doc.selection = Some(other);
    let after = spool.freeze_history(&doc, Some(&before), bytes, &ctx).unwrap();
    let old = before.history_read(&doc).thaw_with_limit(&ctx, charged).unwrap();
    check(&old, SMALL, "repeat");
    let fresh = after.history_read(&old).thaw_with_limit(&ctx, bytes).unwrap();
    let mask = fresh.selection.unwrap();
    assert_eq!(mask.value(0, 0), !BASE);
    assert_eq!(mask.page([1, 1]), old.selection.unwrap().page([1, 1]));
}
