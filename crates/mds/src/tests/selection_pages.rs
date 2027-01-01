//! Real MDS 2 saves and opens of synthetic A16 selections. The source
//! already shares its pages so the setup cannot dominate the load peak.
use super::*;
use mousedraw_canvas::{EDGE, Editor, PIXELS, SelectionPage};
use std::{collections::HashSet, time::Instant};

const PAGE_BYTES: usize = 2 * PIXELS;

struct Observed<'a> {
    bytes: Cursor<&'a [u8]>,
    target: u64,
    reads: usize,
}

impl Read for Observed<'_> {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        let start = self.bytes.position();
        let n = self.bytes.read(out)?;
        if (start..start + n as u64).contains(&self.target) {
            self.reads += 1;
        }
        Ok(n)
    }
}

impl Seek for Observed<'_> {
    fn seek(&mut self, position: SeekFrom) -> std::io::Result<u64> {
        self.bytes.seek(position)
    }
}

fn rectangle(edge: u32) -> (usize, usize) {
    let dir = tempdir().unwrap();
    let path = dir.path().join("selection.mds");
    let ctx = Context::standalone();
    let side = edge / EDGE;
    let count = (side as usize - 2).pow(2);
    {
        let mut doc = Document::new(edge, edge, Depth::Sixteen).unwrap();
        let mut selection = Selection::new([edge; 2], 0);
        let white = Arc::new(SelectionPage::new(vec![u16::MAX; PIXELS]).unwrap());
        for y in 1..side - 1 {
            for x in 1..side - 1 {
                selection.set_shared_page([x, y], white.clone()).unwrap();
            }
        }
        doc.selection = Some(selection);
        checkpoint(&path, &doc, None, 1, &ctx).unwrap();
    }
    let file = fs::read(&path).unwrap();
    let (target, required) = {
        let mut probe = Reader::new(Cursor::new(file.as_slice())).unwrap();
        let plane = probe.body.selection.unwrap().plane;
        let entries = plane.entries(&mut probe.input, [side; 2], block::ALPHA).unwrap();
        assert_eq!(entries.len(), count);
        let first = entries[0].1;
        assert!(entries.iter().all(|(_, b)| *b == first));
        let required = probe.summary().required_bytes;
        assert!(required >= count * PAGE_BYTES);
        assert!(probe.document(required - 1, &ctx).is_err());
        (first.at, required)
    };
    let mut reader = Reader::new(Observed {
        bytes: Cursor::new(file.as_slice()),
        target,
        reads: 0,
    }).unwrap();
    reader.input.reads = 0;
    let started = Instant::now();
    let doc = reader.document(required, &ctx).unwrap();
    let load_us = started.elapsed().as_micros();
    let selection = doc.selection.as_ref().unwrap();
    assert_eq!(selection.bytes(), count * PAGE_BYTES);
    for n in [EDGE - 1, EDGE, edge - EDGE - 1, edge - EDGE] {
        let expected = if (EDGE..edge - EDGE).contains(&n) { u16::MAX } else { 0 };
        assert_eq!(selection.value(n, EDGE), expected);
        assert_eq!(selection.value(EDGE, n), expected);
    }
    let mut unique = HashSet::new();
    for ([x, y], page) in selection.shared_pages() {
        assert!((1..side - 1).contains(&x) && (1..side - 1).contains(&y));
        if unique.insert(Arc::as_ptr(page)) {
            assert!(page.values().iter().all(|&a| a == u16::MAX));
        }
    }
    let reads = reader.input.reads;
    let resident = unique.len();
    assert!((1..=count).contains(&reads) && (1..=count).contains(&resident));
    #[cfg(target_os = "linux")]
    let peak_kib = fs::read_to_string("/proc/self/status").ok().and_then(|s| {
        s.lines().find_map(|line| {
            line.strip_prefix("VmHWM:")?.split_whitespace().next()?.parse::<usize>().ok()
        })
    });
    #[cfg(not(target_os = "linux"))]
    let peak_kib: Option<usize> = None;
    eprintln!(
        "a16_selection edge={edge} logical_pages={count} logical_bytes={} required={required} \
         resident_pages={resident} resident_bytes={} block_reads={reads} load_us={load_us} peak_kib={peak_kib:?}",
        selection.bytes(), resident * PAGE_BYTES,
    );
    (reads, resident)
}

#[test]
fn rectangle_keeps_the_full_logical_budget_and_exact_boundaries() {
    rectangle(6 * EDGE);
}

#[test]
#[ignore = "Run each size in its own process to isolate the RSS high-water mark"]
fn selection_memory_tier() {
    let edge = std::env::var("MD_TEST_SELECTION_EDGE")
        .map(|v| v.parse::<u32>().unwrap())
        .unwrap_or(8192);
    assert!(matches!(edge, 2048 | 4096 | 8192));
    rectangle(edge);
}

#[test]
fn partial_coverage_hidden_rgb_undo_and_history_survive_a_local_edit() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("history.mds");
    let ctx = Context::standalone();
    let mut doc = Document::new(2 * EDGE + 1, EDGE, Depth::Sixteen).unwrap();
    let mut selection = Selection::new(doc.dimensions(), 65535);
    let mut values = vec![37_733; PIXELS];
    values[0] = 0;
    values[PIXELS - 1] = 65535;
    let page = Arc::new(SelectionPage::new(values).unwrap());
    for x in 0..2 {
        selection.set_shared_page([x, 0], page.clone()).unwrap();
    }
    doc.selection = Some(selection);
    let hidden = [15, 65_123, 31_737, 0];
    doc.active_mut().pixels.row_mut(0, 0, 1)[0] = hidden;
    checkpoint(&path, &doc, None, 1, &ctx).unwrap();
    let (first, stamp) = load(&path, &ctx).unwrap();
    let mut editor = Editor::new(first.clone());
    let check = |d: &Document, value: u16| {
        let s = d.selection.as_ref().unwrap();
        assert_eq!(s.value(0, 0), 0);
        assert_eq!(s.value(1, 0), value);
        assert_eq!(s.value(EDGE, 0), 0);
        assert_eq!(s.value(EDGE + 1, 0), 37_733);
        assert_eq!(s.value(2 * EDGE - 1, EDGE - 1), 65535);
        assert_eq!(s.value(2 * EDGE, 0), 65535);
        assert_eq!(d.active_layer().pixels.pixel(0, 0), hidden);
    };
    editor.edit("A16", |d| {
        d.selection.as_mut().unwrap().row_mut(1, 0)[0] = 511;
        Ok(())
    }).unwrap();
    check(&first, 37_733);
    check(editor.doc(), 511);
    assert!(editor.undo());
    check(editor.doc(), 37_733);
    assert!(editor.redo());
    check(editor.doc(), 511);
    checkpoint(&path, editor.doc(), Some(&stamp), 2, &ctx).unwrap();
    check(&load_version(&path, 1, &ctx).unwrap(), 37_733);
    check(&load(&path, &ctx).unwrap().0, 511);
}
