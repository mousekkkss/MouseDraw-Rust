//! The previous image owns actual independent buffers. A parked history
//! count alone would not show whether another reader still pins the words.
use super::*;
use crate::Event;
use mousedraw_canvas::{Brush, Depth, StrokeSpec, Tile, Tiles, Tool, tiles::{BYTES, EDGE, PIXELS}};
use std::{collections::BTreeSet, sync::{Arc, Weak}};

const CURRENT: [u16; 4] = [31, 893, 1025, 51327];

fn budget(available_mib: u32, low: bool) -> Event {
    Event::MemoryBudget { total_mib: 512, available_mib, low }
}

fn edit(d: &mut Desk, count: u32) -> Vec<Weak<Tile>> {
    let mut doc = Document::new(16 * EDGE, 7 * EDGE, Depth::Sixteen).unwrap();
    let keys: BTreeSet<_> = (0..count).map(|i| [i % 16, i / 16]).collect();
    let mut watched = Vec::new();
    let mut next = Tiles::default();
    let tile = Tile::from_pixels(vec![CURRENT; PIXELS]).unwrap();
    let page = Arc::new(tile.compact_rows().unwrap());
    for &key in &keys {
        let [x, y] = key;
        let hidden = [311, (x + y * 16) as u16, 57013, 0];
        let old = Arc::new(Tile::from_pixels(vec![hidden; PIXELS]).unwrap());
        assert_eq!(old.buffer_bytes(), BYTES);
        watched.push(Arc::downgrade(&old));
        doc.active_mut().pixels.set(key, Some(old));
        next.set(key, Some(page.clone()));
    }
    d.editor = Editor::new(doc);
    d.editor.edit_plane("paint", next, keys).unwrap();
    assert_eq!(d.editor.history_bytes(), count as usize * BYTES);
    watched
}

fn begin(d: &mut Desk) {
    assert!(d.editor.begin(StrokeSpec {
        brush: Brush::studio_default(Tool::Brush), tool: Tool::Brush,
        seed: 29, color: [127, 773, 18, 65535],
    }));
}

#[test]
fn a_live_trim_releases_fourteen_mib_only_after_the_verified_receipt() {
    // 192 MiB already allowed this before the trim. At 256 and 384 MiB
    // the old thresholds were 16 and 24 MiB, both above this single step.
    for free in [192, 256, 384] {
        let temp = tempfile::tempdir().unwrap();
        let mut d = Desk::new(temp.path().to_owned(), true, None);
        d.event(budget(free, false));
        let watched = edit(&mut d, 112);
        begin(&mut d);
        d.poll_resources();
        if free != 192 {
            assert!(!d.resources.cold.busy());
            d.event(Event::MemoryPressure);
            d.poll_resources();
        }
        assert!(d.resources.cold.saving.as_ref().unwrap().expedited);
        assert_eq!(d.editor.parked().count(), 0);
        assert!(watched.iter().all(|old| old.strong_count() != 0));
        drain(&mut d);
        assert!(d.editor.drawing());
        assert_eq!(d.editor.parked().count(), 1);
        assert_eq!(d.editor.history_bytes(), 0);
        assert!(watched.iter().all(|old| old.strong_count() == 0));
        d.editor.cancel();
        assert_eq!(d.editor.doc().current_plane().pixel(0, 0), CURRENT);
        d.step_history(false);
        drain(&mut d);
        for i in 0..112 {
            let (x, y) = (i % 16 * EDGE, i / 16 * EDGE);
            assert_eq!(d.editor.doc().current_plane().pixel(x, y), [311, i as u16, 57013, 0]);
        }
        d.step_history(true);
        drain(&mut d);
        assert_eq!(d.editor.doc().current_plane().pixel(15 * EDGE, 6 * EDGE), CURRENT);
        assert!(d.resources.warning.is_empty());
    }
}

#[test]
fn a_trim_respects_the_hot_limit_os_gate_redo_and_disabled_scratch() {
    let temp = tempfile::tempdir().unwrap();
    let mut d = Desk::new(temp.path().to_owned(), true, None);
    d.event(budget(256, false));
    d.event(Event::MemoryPressure);
    let keep = |d: &mut Desk| {
        d.poll_resources();
        assert!(!d.resources.cold.busy());
        assert_eq!(d.editor.parked().count(), 0);
        assert!(d.resources.warning.is_empty());
    };
    drop(edit(&mut d, 96));
    begin(&mut d);
    keep(&mut d); // Exactly 12 MiB.
    d.editor.cancel();
    drop(edit(&mut d, 112));
    keep(&mut d); // No next contact.
    assert!(d.editor.undo());
    begin(&mut d);
    keep(&mut d); // The user can still redo.
    d.editor.cancel();
    assert!(d.editor.redo());
    begin(&mut d);
    for (free, os_low) in [(385, false), (0, false), (256, true), (384, true)] {
        d.event(budget(free, os_low));
        keep(&mut d);
    }
    d.now += 16.;
    d.event(budget(256, false));
    keep(&mut d); // The trim has expired.
    let mut limits = d.resources.limits.clone();
    limits.scratch = 0;
    d.resources.configure(limits);
    d.event(Event::MemoryPressure);
    keep(&mut d);
    d.editor.cancel();
    assert!(d.editor.undo());
    assert!(d.editor.redo());
}

#[test]
fn a_trim_before_the_first_receipt_is_observed_once_and_does_not_cancel_undo() {
    for trim in [true, false] {
        let temp = tempfile::tempdir().unwrap();
        let mut d = Desk::new(temp.path().to_owned(), true, None);
        let _watch = edit(&mut d, 4);
        d.resources.begin_spill(&d.editor, &d.data, 0).unwrap();
        assert!(d.resources.spool.is_none());
        if trim { d.event(Event::MemoryPressure); }
        assert_eq!(d.resources.cold.trim_after_io, trim);
        drain(&mut d);
        assert!(!d.resources.cold.trim_after_io);
        let disk = d.resources.spool.as_ref().unwrap().1.clone();
        assert_eq!(disk.buffer_expiry().is_none(), trim);
        assert_eq!(d.editor.parked().count(), 1);
        d.step_history(false);
        assert!(d.resources.cold.reading.is_some());
        if !trim { d.event(Event::MemoryPressure); }
        drain(&mut d);
        assert_eq!(disk.buffer_expiry().is_some(), trim);
        assert!(!d.resources.cold.trim_after_io);
        assert_eq!(d.editor.doc().current_plane().pixel(EDGE, 0), [311, 1, 57013, 0]);
        d.step_history(true);
        drain(&mut d);
        assert_eq!(d.editor.doc().current_plane().pixel(EDGE, 0), CURRENT);
        assert!(d.resources.warning.is_empty());
    }
}
