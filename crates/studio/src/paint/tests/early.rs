//! Hold only the terminal pen reply. The archive, read-back, cancellation,
//! scheduler and owner-side history transaction are the production paths.
use super::*;
use crate::{Event, desk::Desk};
use mousedraw_canvas::{HistoryId, Tile, tiles::{EDGE, PIXELS}};
use mousedraw_workset::{Context, Priority, Spool};
use std::{collections::BTreeSet, path::Path, sync::{Arc, Weak}};

const HIDDEN: [u16; 4] = [841, 1939, 43957, 0];
const FINAL: [u16; 4] = [1525, 39127, 273, 58421];

fn spec() -> StrokeSpec {
    StrokeSpec { brush: Brush { size: 4096., ..Brush::studio_default(Tool::Brush) },
        seed: 827, tool: Tool::Brush, color: FINAL }
}

fn region(count: u32, color: [u16; 4]) -> (Tiles, BTreeSet<[u32; 2]>) {
    let tile = Arc::new(Tile::from_pixels(vec![color; PIXELS]).unwrap());
    let mut pixels = Tiles::default();
    let keys = (0..count).map(|i| {
        let xy = [i % 32, i / 32];
        pixels.set(xy, Some(tile.clone()));
        xy
    }).collect();
    (pixels, keys)
}

fn budget(free: u32, low: bool) -> Event {
    Event::MemoryBudget { available_mib: free, total_mib: 512, low }
}

fn seal() -> Packet {
    let (pixels, keys) = region(512, FINAL);
    Packet { id: 1, ack: 1, pixels, change: Change::Tiles(keys), sealed: Some(true),
        work: None, refused: false, completed: Instant::now() }
}

struct Contact {
    d: Desk,
    old: Weak<Tile>,
    work: Receiver<Batch>,
    reply: SyncSender<Packet>,
}

impl Contact {
    fn new(path: &Path, pages: u32, dirty: u32) -> Self {
        let mut d = Desk::new(path.to_owned(), true, None);
        d.raw.focused = true;
        d.gallery.open = false;
        let (tx, work) = sync_channel(2);
        let (reply, rx) = sync_channel(2);
        d.paint = Paint::with_lane(Some(Lane { tx, rx, redirect: None }));
        d.event(budget(352, false));
        d.event(Event::MemoryPressure);
        d.editor = Editor::new(Document::new(32 * EDGE, 16 * EDGE, Depth::Sixteen).unwrap());
        d.poll_resources();
        let (before, keys) = region(pages, HIDDEN);
        let old = Arc::downgrade(before.tile([0, 0]).unwrap());
        d.editor.edit_plane("previous", before, keys).unwrap();
        let (id, stored) = d.editor.cold_snapshot(0).unwrap();
        let root = d.resources.limits.root(path).unwrap();
        let disk = Spool::new(&root, 64 << 20).unwrap();
        let prior = disk.freeze_snapshot(stored, None, 128 << 20, &Context::standalone()).unwrap();
        d.resources.cold.accept(&mut d.editor, id, prior);
        d.resources.spool = Some((root, disk));
        assert!(d.paint.start(&mut d.editor, spec(), InkPoint::new(1400., 912., 0.71, 100)));
        assert!(!work.try_recv().unwrap().end);
        let (pixels, keys) = region(dirty, [4, 1, 39125, 31772]);
        let mut prefix = d.editor.doc().current_plane().clone();
        for &key in &keys { prefix.set(key, pixels.tile(key).cloned()); }
        d.paint.acknowledge(&mut d.editor, &mut d.timing, Packet {
            id: 1, ack: 1, pixels: prefix, change: Change::Tiles(keys),
            sealed: None, work: None, refused: false, completed: Instant::now(),
        });
        assert!(!d.paint.large_ending(&d.editor, false));
        let up = InkPoint::new(1966., 912., 0.41, 6200);
        d.paint.release_at(&mut d.editor, up, Instant::now());
        let last = work.try_recv().unwrap();
        assert!(last.end && last.up == Some(up));
        assert!(d.paint.large_ending(&d.editor, false));
        Self { d, old, work, reply }
    }

    fn stage(&mut self) -> HistoryId {
        let d = &mut self.d;
        d.poll_resources();
        let cold = &d.resources.cold;
        let (id, _) = cold.early_status(&d.editor).unwrap();
        assert!(d.editor.preparing(id) && cold.archive(id).is_none());
        assert!(d.paint.pending_park.as_ref().unwrap().preparing(&d.editor));
        id
    }

    fn completed_before_seal(&mut self) -> HistoryId {
        let id = self.stage();
        let d = &mut self.d;
        let start = Instant::now();
        while d.resources.cold.early_status(&d.editor) == Some((id, true)) {
            assert!(start.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(1));
            d.poll_resources();
        }
        d.poll_resources();
        assert_eq!(d.resources.cold.early_status(&d.editor), Some((id, false)));
        assert!(d.resources.cold.archive(id).is_none());
        assert_eq!(d.editor.history_cursor(), 1);
        assert_eq!(d.editor.parked().count(), 1);
        assert!(d.paint.try_park(&mut d.editor));
        assert_eq!(d.editor.try_snapshot().unwrap().1.current_plane().pixel(4, 5), HIDDEN);
        assert_ne!(self.old.strong_count(), 0);
        id
    }
}

#[test]
fn verified_offer_becomes_readable_before_queued_down_without_pinning_old_pages() {
    let dir = tempfile::tempdir().unwrap();
    let mut f = Contact::new(dir.path(), 512, 256);
    let id = f.completed_before_seal();
    let d = &mut f.d;
    assert!(d.paint.start(&mut d.editor, spec(), InkPoint::new(1500., 984., 0.65, 7500)));
    d.paint.acknowledge(&mut d.editor, &mut d.timing, seal());
    assert_eq!(f.old.strong_count(), 0);
    assert_eq!(d.editor.waiting_for(false), Some(id));
    assert_eq!(d.editor.history_bytes(), 0);
    assert!(d.resources.cold.archive(id).is_some());
    assert!(!d.resources.cold.older.contains_key(&id));
    d.paint.poll(&mut d.editor, &mut d.timing);
    let next = f.work.try_recv().unwrap();
    assert_eq!(next.init.unwrap().0.current_plane().pixel(7, 9), FINAL);
    d.paint.cancel(&mut d.editor);
    d.finish_ink();
    let restored = d.resources.cold.older[&id].thaw(&Context::standalone()).unwrap();
    assert!(d.editor.resume_history(false, id, restored).unwrap());
    assert_eq!(d.editor.doc().current_plane().pixel(0, 0), HIDDEN);
    assert!(d.editor.redo());
    assert_eq!(d.editor.doc().current_plane().pixel(0, 0), FINAL);
}

#[test]
fn late_ticket_can_park_after_the_normal_seal_even_without_a_notice() {
    let dir = tempfile::tempdir().unwrap();
    let mut f = Contact::new(dir.path(), 512, 256);
    let id = f.stage();
    let d = &mut f.d;
    d.paint.pending_park = None;
    d.paint.acknowledge(&mut d.editor, &mut d.timing, seal());
    assert!(d.editor.history_bytes() > 0 && d.resources.cold.archive(id).is_none());
    let start = Instant::now();
    while d.resources.cold.busy() {
        d.poll_resources();
        assert!(start.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(d.editor.waiting_for(false), Some(id));
    assert!(d.resources.cold.older.contains_key(&id));
    assert_eq!(f.old.strong_count(), 0);
}

#[test]
fn cancelled_refused_and_explicitly_flushed_contacts_never_adopt_a_speculative_copy() {
    for mode in 0..3 {
        let dir = tempfile::tempdir().unwrap();
        let mut f = Contact::new(dir.path(), 512, 256);
        let id = f.completed_before_seal();
        let d = &mut f.d;
        if mode == 2 {
            assert!(f.reply.try_send(seal()).is_ok());
            d.finish_ink();
            assert!(d.editor.undo());
        } else {
            let mut stopped = seal();
            stopped.refused = mode == 1;
            stopped.sealed = (!stopped.refused).then_some(false);
            d.paint.acknowledge(&mut d.editor, &mut d.timing, stopped);
            d.poll_resources();
            if mode == 1 {
                assert!(d.paint.recovery.is_none() && d.paint.trails[0].retry);
                d.paint.dispatch(&d.editor);
                assert_eq!(f.work.try_recv().unwrap().id, 0);
                let retry = f.work.try_recv().unwrap();
                assert!(retry.retry && retry.end && retry.up.is_some());
                d.paint.acknowledge(&mut d.editor, &mut d.timing, seal());
                assert_ne!(d.editor.cold_snapshot(0).unwrap().0, id);
                assert!(d.editor.undo());
            }
        }
        assert!(!d.resources.cold.busy() && d.resources.cold.archive(id).is_none());
        assert_eq!(d.editor.doc().current_plane().pixel(7, 9), HIDDEN);
        assert_eq!(d.editor.history_cursor(), 1);
        assert!(d.resources.warning.is_empty());
    }
}

#[test]
fn scratch_refusal_does_not_delay_or_replace_the_normal_postcommit_write() {
    let dir = tempfile::tempdir().unwrap();
    let mut f = Contact::new(dir.path(), 512, 256);
    let disk = f.d.resources.spool.as_ref().unwrap().1.clone();
    disk.set_limit(0);
    let id = f.completed_before_seal();
    disk.set_limit(64 << 20);
    let d = &mut f.d;
    d.paint.acknowledge(&mut d.editor, &mut d.timing, seal());
    assert!(d.resources.cold.archive(id).is_none());
    assert_eq!(d.editor.cold_snapshot(0).unwrap().0, id);
    d.poll_resources();
    assert!(d.resources.cold.busy() && d.resources.cold.early_status(&d.editor).is_none());
    let start = Instant::now();
    while d.resources.cold.busy() {
        d.poll_resources();
        assert!(start.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(d.resources.warning.is_empty());
    assert_eq!(d.editor.waiting_for(false), Some(id));
    let before = d.resources.cold.older[&id].thaw(&Context::standalone()).unwrap();
    assert_eq!(before.current_plane().pixel(0, 0), HIDDEN);
}

#[test]
fn only_large_acknowledged_constrained_releases_can_borrow_an_idle_save_lane() {
    let dir = tempfile::tempdir().unwrap();
    for (n, dirty) in [(511, 256), (512, 255)] {
        let mut f = Contact::new(&dir.path().join(n.to_string()), n, dirty);
        f.d.poll_resources();
        assert!(!f.d.resources.cold.busy());
    }
    let mut f = Contact::new(dir.path(), 512, 256);
    let d = &mut f.d;
    let refused = |d: &mut Desk| {
        d.poll_resources();
        assert!(!d.resources.cold.busy());
    };
    let up = d.paint.trails[0].up.take();
    refused(d);
    d.paint.trails[0].up = up;
    d.paint.trails[0].initial_compact_serial = false;
    refused(d);
    d.paint.trails[0].initial_compact_serial = true;
    d.paint.trails[0].spec.brush.size = 2048.;
    refused(d);
    d.paint.trails[0].spec.brush.size = 4096.;
    for (free, low) in [(0, false), (191, false), (352, true), (448, false)] {
        d.event(budget(free, low));
        refused(d);
    }
    d.event(budget(352, false));
    d.event(Event::PowerSaver(true));
    refused(d);
    d.event(Event::PowerSaver(false));
    d.event(Event::ThermalLevel(3));
    refused(d);
    d.event(Event::ThermalLevel(0));
    refused(d);
    d.now += 3.;
    for lane in [Priority::Interactive, Priority::Save] {
        let (resume, waiting) = sync_channel(1);
        let job = d.resources.queue().unwrap().submit(lane, 1, move |_| {
            waiting.recv_timeout(Duration::from_secs(8)).map_err(|_| "timeout".to_owned())
        }).unwrap();
        refused(d);
        resume.send(()).unwrap();
        job.join().unwrap();
    }
    let id = f.stage();
    f.d.event(Event::PowerSaver(true));
    f.d.poll_resources();
    assert!(!f.d.resources.cold.busy() && f.d.resources.cold.archive(id).is_none());
    assert_eq!(f.d.editor.try_snapshot().unwrap().1.current_plane().pixel(0, 0), HIDDEN);
}

#[test]
fn the_previous_wide_step_can_park_before_a_second_writer_even_during_an_alarm() {
    for (free, low) in [(0, true), (256, true), (341, false)] {
        let dir = tempfile::tempdir().unwrap();
        let mut d = Desk::new(dir.path().to_owned(), true, None);
        let (tx, work) = sync_channel(2);
        let (_reply, rx) = sync_channel(2);
        d.paint = Paint::with_lane(Some(Lane { tx, rx, redirect: None }));
        d.event(budget(free, low));
        let mut doc = Document::new(32 * EDGE, 24 * EDGE, Depth::Sixteen).unwrap();
        let (old, _) = region(768, HIDDEN);
        let held = Arc::downgrade(old.tile([0, 0]).unwrap());
        doc.active_mut().pixels = old;
        d.editor = Editor::new(doc);
        let (new, keys) = region(768, FINAL);
        d.editor.edit_plane("previous", new, keys).unwrap();
        d.poll_resources();
        assert_eq!(d.editor.history_bytes(), 96 << 20);
        assert!(!d.resources.cold.busy()); // No live writer yet.
        d.paint.set_workload(false, true, true);
        assert!(d.paint.start(&mut d.editor, spec(), InkPoint::new(701., 832., 0.6, 10)));
        assert!(!work.try_recv().unwrap().end);
        assert!(d.paint.wide_compact_writer(&d.editor, 512));
        d.paint.trails[0].retry = true;
        d.poll_resources();
        assert!(!d.resources.cold.busy());
        d.paint.trails[0].retry = false;
        d.poll_resources();
        assert!(d.resources.cold.busy() && held.strong_count() > 0);
        let drain = |d: &mut Desk| {
            let start = Instant::now();
            while d.resources.cold.busy() {
                assert!(start.elapsed() < Duration::from_secs(10));
                d.poll_resources();
                std::thread::sleep(Duration::from_millis(1));
            }
            assert!(d.resources.warning.is_empty());
        };
        drain(&mut d);
        assert_eq!(held.strong_count(), 0);
        d.paint.cancel(&mut d.editor);
        let id = d.editor.waiting_for(false).unwrap();
        assert_eq!(d.editor.doc().current_plane().pixel(0, 0), FINAL);
        if free == 0 {
            d.step_history(false);
            assert_eq!(d.editor.waiting_for(false), Some(id));
            assert!(d.message.contains("系统可用内存过低") && !d.resources.cold.busy());
            d.event(budget(341, false));
        }
        d.step_history(false);
        drain(&mut d);
        assert_eq!(d.editor.doc().current_plane().pixel(0, 0), HIDDEN);
        d.step_history(true);
        drain(&mut d);
        assert_eq!(d.editor.doc().current_plane().pixel(0, 0), FINAL);
        // The timeline includes both the initial state and the edit.
        assert_eq!((d.editor.history_cursor(), d.editor.history_len()), (1, 2));
    }
}

#[test]
fn split_wide_release_can_overlap_storage_without_a_trim_but_never_under_an_alarm() {
    use mousedraw_ink::{PaintMode, Paper, Texture, blend::Blend};
    let tmp = tempfile::tempdir().unwrap();
    for (total, free, alarm, multiply, expect) in [
        (1024, 682, false, false, true), (1024, 682, false, true, true),
        (512, 341, false, true, true), (1024, 191, false, true, false),
        (1024, 256, true, true, false), (1025, 682, false, false, false),
        (0, 0, false, false, false),
    ] {
        let case = format!("{total}-{free}-{alarm}-{multiply}");
        let mut d = Desk::new(tmp.path().join(case.as_str()), true, None);
        d.raw.focused = true;
        d.gallery.open = false;
        d.event(Event::MemoryBudget { total_mib: total, available_mib: free, low: alarm });
        d.poll_resources();
        d.editor = Editor::new(Document::new(32 * EDGE, 24 * EDGE, Depth::Sixteen).unwrap());
        let (before, keys) = region(768, HIDDEN);
        d.editor.edit_plane("base", before, keys).unwrap();
        let (id, stored) = d.editor.cold_snapshot(0).unwrap();
        let root = d.resources.limits.root(&d.data).unwrap();
        let disk = Spool::new(&root, 64 << 20).unwrap();
        let prior = disk.freeze_snapshot(stored, None, 128 << 20, &Context::standalone()).unwrap();
        d.resources.cold.accept(&mut d.editor, id, prior);
        d.resources.spool = Some((root, disk));
        let (tx, work) = sync_channel(2);
        let (_reply, rx) = sync_channel(2);
        d.paint = Paint::with_lane(Some(Lane { tx, rx, redirect: None }));
        d.paint.set_workload(false, false, true);
        let mut s = spec();
        s.brush.texture = Texture::new(2, 2, vec![12, 234, 7890, 65534]);
        s.brush.texture_strength = 0.71;
        if multiply {
            s.brush.tip = Texture::new(2, 1, vec![489, 12200]);
            s.brush.paint_mode = PaintMode::Color(Blend::Multiply);
        } else {
            s.brush.tip = Texture::colored(1, 1, vec![[33, 165, 703, 199]]);
            s.brush.paper = Some(Paper { depth: 0.4, stretch: 1.1 });
        }
        assert!(compact_coat(d.editor.doc(), &s));
        assert!(d.paint.start(&mut d.editor, s, InkPoint::new(61., 53., 0.75, 10)));
        assert!(work.try_recv().unwrap().parallel);
        let (pixels, keys) = region(768, FINAL);
        d.paint.acknowledge(&mut d.editor, &mut d.timing, Packet {
            id: 1, ack: 1, pixels, change: Change::Tiles(keys),
            sealed: None, work: None, refused: false, completed: Instant::now(),
        });
        d.paint.release_at(&mut d.editor, InkPoint::new(63., 53., 0.81, 3999), Instant::now());
        assert!(work.try_recv().unwrap().end);
        assert!(!d.paint.trails[0].initial_compact_serial);
        d.poll_resources();
        assert_eq!(d.resources.cold.early_status(&d.editor).is_some(), expect, "{case}");
        // Once a real lift has arrived a later pointer cancel must leave
        // that tail alone. Resolve the held worker reply as a no-op.
        d.paint.cancel(&mut d.editor);
        assert!(d.paint.busy());
        assert_eq!(d.resources.cold.early_status(&d.editor).is_some(), expect);
        let mut stopped = seal();
        stopped.sealed = Some(false);
        d.paint.acknowledge(&mut d.editor, &mut d.timing, stopped);
        assert!(!d.paint.busy());
        d.poll_resources();
        assert!(d.resources.cold.early_status(&d.editor).is_none());
        assert_eq!(d.editor.waiting_for(false), Some(id));
        assert_eq!(d.editor.doc().current_plane().pixel(0, 0), HIDDEN);
    }
}
