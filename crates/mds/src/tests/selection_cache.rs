//! Production-specific checks. Keep the old/new process baseline separate.
use super::*;
use crate::block::{ALPHA, INDEX, ROOT, SLOT, digest};
use mousedraw_canvas::{EDGE, PIXELS, SelectionPage};
use std::{
    cell::Cell,
    sync::atomic::{AtomicBool, Ordering},
};

const CAP: usize = 4 << 20;
const BASE: u16 = 17;

thread_local! {
    // Limit only explicit A16 page and save-directory reservations.
    static LEFT: Cell<Option<usize>> = const { Cell::new(None) };
}

pub(crate) fn request(count: usize) -> usize {
    match LEFT.get() {
        None => count,
        Some(0) => usize::MAX,
        Some(n) => {
            LEFT.set(Some(n - 1));
            count
        }
    }
}

fn limited<T>(count: usize, run: impl FnOnce() -> T) -> T {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            LEFT.set(None);
        }
    }
    assert!(LEFT.replace(Some(count)).is_none());
    let _reset = Reset;
    run()
}

fn selected(patterns: &[u16]) -> Document {
    let mut doc = Document::new(EDGE * patterns.len() as u32, EDGE, Depth::Sixteen).unwrap();
    let mut selection = Selection::new(doc.dimensions(), BASE);
    for (x, &value) in patterns.iter().enumerate() {
        let mut values = vec![value; PIXELS];
        values[0] = 0;
        values[PIXELS - 1] = u16::MAX;
        selection.set_page([x as u32, 0], values).unwrap();
    }
    doc.selection = Some(selection);
    doc
}

#[test]
fn four_interleaved_pages_share_only_within_one_load_and_detach_on_edit() {
    let ctx = Context::standalone();
    let source = selected(&[1, 257, 65_531, 4093].repeat(4));
    let bytes = encode_embedded(&source, CAP, &ctx).unwrap();
    let mut reader = Reader::new(Cursor::new(bytes)).unwrap();
    let mut first = limited(4, || reader.document(CAP, &ctx)).unwrap();
    assert_same(&source, &first);
    let pages = |doc: &Document| -> Vec<Arc<SelectionPage>> {
        doc.selection.as_ref().unwrap().shared_pages().map(|(_, p)| p.clone()).collect()
    };
    let before = pages(&first);
    for (i, p) in before.iter().enumerate() {
        assert!(Arc::ptr_eq(p, &before[i % 4]));
        assert_eq!(p.values()[0], 0);
        assert_eq!(p.values()[PIXELS - 1], u16::MAX);
    }
    let second = reader.document(CAP, &ctx).unwrap();
    assert!(!Arc::ptr_eq(&before[0], &pages(&second)[0]));
    first.selection.as_mut().unwrap().row_mut(4 * EDGE + 1, 0)[0] = 65_530;
    let after = pages(&first);
    for (i, (a, b)) in before.iter().zip(&after).enumerate() {
        assert_eq!(Arc::ptr_eq(a, b), i != 4);
    }
    assert_eq!(before[4].values()[1], 1);
    assert_eq!(after[4].values()[1], 65_530);
    assert_same(&source, &second);
    let weak = Arc::downgrade(&before[0]);
    drop((first, before, after));
    assert!(weak.upgrade().is_none());
    let different = selected(&[1, 257, 65_531, 4093, 71, 1, 257]);
    let bytes = encode_embedded(&different, CAP, &ctx).unwrap();
    assert_same(&different, &decode_with_limit(&bytes, CAP, &ctx).unwrap());
}

#[test]
fn refused_first_page_and_save_directory_keep_the_committed_selection() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("a16.mds");
    let ctx = Context::standalone();
    let mut doc = selected(&[4093, 4093]);
    let first = checkpoint(&path, &doc, None, 1, &ctx).unwrap();
    let bytes = fs::read(&path).unwrap();
    let mut reader = Reader::new(Cursor::new(bytes.as_slice())).unwrap();
    for repair in [false, true] {
        let error = limited(0, || reader.materialize(CAP, repair, &ctx));
        assert_eq!(error.err().as_deref(), Some(BUDGET));
    }
    assert_same(&doc, &limited(1, || reader.document(CAP, &ctx)).unwrap());
    doc.selection.as_mut().unwrap().row_mut(0, 0)[0] = 43_217;
    let rejected = limited(0, || checkpoint(&path, &doc, Some(&first.stamp), 2, &ctx));
    assert_eq!(rejected.err().as_deref(), Some(crate::write::LOW_MEMORY));
    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert_same(&selected(&[4093, 4093]), &load(&path, &ctx).unwrap().0);
    checkpoint(&path, &doc, Some(&first.stamp), 2, &ctx).unwrap();
    assert_same(&doc, &load(&path, &ctx).unwrap().0);
}

fn raw(file: &mut Vec<u8>, kind: u8, bytes: &[u8]) -> Block {
    let block = Block {
        at: file.len() as u64,
        stored: bytes.len() as u32,
        raw: bytes.len() as u32,
        codec: 0,
        kind,
        digest: digest(kind, bytes),
    };
    file.extend_from_slice(bytes);
    block
}

// Build a second valid physical copy instead of relying on the writer
// (which deliberately emits only one). Both slots and the index are valid.
fn copies() -> (Vec<u8>, Block, Block) {
    let ctx = Context::standalone();
    let bytes = encode_embedded(&selected(&[54321; 4]), CAP, &ctx).unwrap();
    let reader = Reader::new(Cursor::new(bytes)).unwrap();
    let mut body = reader.body;
    let mut head = reader.head;
    let mut file = vec![0; START as usize];
    let words = 54321u16.to_le_bytes().repeat(PIXELS);
    let a = raw(&mut file, ALPHA, &words);
    let b = raw(&mut file, ALPHA, &words);
    let mut records = Vec::new();
    for (x, block) in [a, a, b, a].into_iter().enumerate() {
        crate::directory::record(&mut records, [x as u32, 0], block);
    }
    body.selection.as_mut().unwrap().plane.index = Some(raw(&mut file, INDEX, &records));
    let root = crate::fields::encode(&body).unwrap().unwrap();
    head.root = raw(&mut file, ROOT, &root);
    for slot in [0, STRIDE as usize] {
        file[slot..slot + SLOT].copy_from_slice(&head.wire());
    }
    (file, a, b)
}

struct Interrupted {
    bytes: Cursor<Vec<u8>>,
    short: Option<u64>,
    stop: Option<(u64, Arc<AtomicBool>)>,
    watch: u64,
    reads: usize,
}

impl Read for Interrupted {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        let at = self.bytes.position();
        if at == self.watch {
            self.reads += 1;
        }
        let len = match self.short {
            Some(cut) if at <= cut => out.len().min((cut - at) as usize),
            _ => out.len(),
        };
        let n = self.bytes.read(&mut out[..len])?;
        if let Some((target, flag)) = &self.stop
            && at == *target && n != 0
        {
            flag.store(true, Ordering::Release);
        }
        Ok(n)
    }
}

impl Seek for Interrupted {
    fn seek(&mut self, pos: SeekFrom) -> std::io::Result<u64> {
        self.bytes.seek(pos)
    }
}

#[test]
fn identical_digest_at_another_address_requires_its_own_complete_verified_read() {
    let ctx = Context::standalone();
    let (bytes, a, b) = copies();
    assert_eq!(a.digest, b.digest);
    assert_ne!(a.at, b.at);
    let healthy = decode_with_limit(&bytes, CAP, &ctx).unwrap();
    let selection = healthy.selection.unwrap();
    let pages: Vec<_> = selection.shared_pages().map(|(_, p)| p).collect();
    assert!(Arc::ptr_eq(pages[0], pages[1]) && Arc::ptr_eq(pages[0], pages[3]));
    assert!(!Arc::ptr_eq(pages[0], pages[2]));
    for short_read in [false, true] {
        let mut damaged = bytes.clone();
        if !short_read {
            damaged[b.at as usize + 11] ^= 1;
        }
        let mut reader = Reader::new(Interrupted {
            bytes: Cursor::new(damaged),
            short: short_read.then_some(b.at + 11),
            stop: None,
            watch: b.at,
            reads: 0,
        }).unwrap();
        assert!(reader.document(CAP, &ctx).is_err());
        let (copy, _, warnings) = reader.materialize(CAP, true, &ctx).unwrap();
        assert_eq!(reader.input.reads, 2);
        assert_eq!(warnings.len(), 1);
        let coverage = copy.selection.unwrap();
        for (x, value) in [54321, 54321, BASE, 54321].into_iter().enumerate() {
            assert_eq!(coverage.value(x as u32 * EDGE, 0), value);
        }
    }
}

#[test]
fn cancellation_after_the_first_verified_read_stops_before_the_next_distinct_page() {
    let (bytes, a, b) = copies();
    for repair in [false, true] {
        let stop = Arc::new(AtomicBool::new(false));
        let job = Context::from_stop(stop.clone());
        let mut reader = Reader::new(Interrupted {
            bytes: Cursor::new(bytes.clone()),
            short: None,
            stop: Some((a.at, stop)),
            watch: b.at,
            reads: 0,
        }).unwrap();
        let result = reader.materialize(CAP, repair, &job);
        assert_eq!(result.err().as_deref(), Some(job.checkpoint().unwrap_err().as_str()));
        assert_eq!(reader.input.reads, 0);
        assert!(decode_with_limit(&bytes, CAP, &Context::standalone()).is_ok());
    }
}
