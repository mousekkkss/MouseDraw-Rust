//! Control the original mailbox and receipt separately. A shared synthetic
//! tile supplies the real 64 MiB history charge without a 64 MiB allocation.
use super::super::*;
use crate::resources::ColdHistory;
use mousedraw_canvas::{Brush, Depth, Tile, tiles::{EDGE, PIXELS}};
use mousedraw_workset::{Context, FrozenDocument, Spool};
use std::sync::{Arc, OnceLock, Weak};

const HIDDEN: [u16; 4] = [30, 15021, 5511, 0];
const LARGE: u32 = 512;

fn spec(size: f32) -> StrokeSpec {
    // Exercise the real large-brush policy, but keep the impressions in
    // the correctness test small and independent of the machine's speed.
    let brush = Brush {
        size, minimum_size: 0.005, fixed_pressure: Some(0.02), pressure_size: true,
        opacity: 0.79, stabilization: 0., ..Brush::studio_default(Tool::Brush)
    };
    StrokeSpec { brush, tool: Tool::Brush, seed: 81, color: [718, 35786, 55555, 65535] }
}

fn point(t: u64) -> InkPoint {
    let mut p = InkPoint::new(120. + t as f32 * 17., 91., 0.37 + t as f32 * 0.03, t * 4347 + 1);
    p.tilt_x = -0.45;
    p.tilt_y = 0.16;
    p.azimuth = 0.79;
    p
}

struct Fixture {
    paint: Paint,
    ui: Editor,
    inbox: Receiver<Batch>,
    cold: ColdHistory,
    ready: Arc<OnceLock<FrozenDocument>>,
    old: Weak<Tile>,
}

impl Fixture {
    fn new(depth: Depth, count: u32, memory: u32, compact: bool, serial: bool) -> Self {
        let mut doc = Document::new(32 * EDGE, 16 * EDGE, depth).unwrap();
        let tile = Arc::new(Tile::from_pixels(vec![HIDDEN; PIXELS]).unwrap());
        let old = Arc::downgrade(&tile);
        let mut keys = std::collections::BTreeSet::new();
        for i in 0..count {
            let key = [i % 32, i / 32];
            doc.active_mut().pixels.set(key, Some(tile.clone()));
            keys.insert(key);
        }
        let mut ui = Editor::new(doc);
        ui.edit_plane("remove", Tiles::default(), keys).unwrap();
        let id = ui.cold_snapshot(0).unwrap().0;
        let mut cold = ColdHistory::default();
        let (notice, ready) = cold.staged_receipt(id);
        let (tx, inbox) = sync_channel(2);
        let (_out, rx) = sync_channel(2);
        let mut paint = Paint::with_lane(Some(Lane { tx, rx, redirect: None }));
        paint.opening_budget(Some((352, memory, false)));
        paint.set_workload(true, serial, compact);
        paint.pending_park = Some(notice);
        Self { paint, ui, inbox, cold, ready, old }
    }

    fn constrained() -> Self {
        Self::new(Depth::Sixteen, LARGE, 512, true, true)
    }

    fn refuse(&mut self, size: f32) {
        assert!(self.paint.start(&mut self.ui, spec(size), point(0)));
        let down = self.inbox.try_recv().unwrap();
        assert!(!down.retry && !down.end && down.points == [point(0)]);
        let mut active = Some((down.id, Editor::new(self.ui.raster_source())));
        let rejected = Lane::refused(&mut active, 1, None);
        self.paint.acknowledge(&mut self.ui, &mut Timing::default(), rejected);
        assert!(self.paint.trails[0].retry && down.ticket.strong_count() == 0);
        assert_eq!(self.inbox.try_recv().unwrap().id, 0); // abandoned writer
    }

    fn release(&mut self) {
        self.paint.release_at(&mut self.ui, point(3), Instant::now());
    }

    fn waiting(&self) {
        assert!(self.paint.recovery_wake().is_some());
        assert!(self.inbox.try_recv().is_err());
        assert!(self.paint.trails[0].retry && !self.paint.trails[0].seal_sent);
        assert_eq!(self.ui.parked().count(), 0);
        assert_ne!(self.old.strong_count(), 0);
    }
}

#[test]
fn verified_previous_plane_releases_before_one_replay_and_queued_down() {
    let mut f = Fixture::constrained();
    f.refuse(4096.);
    // No delay is charged while the real pen is still down.
    assert!(f.paint.recovery.is_some() && f.paint.recovery_wake().is_none());
    f.paint.point(&mut f.ui, point(1));
    f.paint.resume_segment(&mut f.ui, point(2));
    f.release();
    f.waiting();
    assert!(f.paint.start(&mut f.ui, spec(18.), point(4)));
    let mut timing = Timing::default();
    f.paint.before_acquire(&mut f.ui, &mut timing);
    f.paint.poll(&mut f.ui, &mut timing);
    f.paint.before_canvas(&mut f.ui, &mut timing);
    f.waiting();
    assert_eq!(f.paint.backlog(), 5);

    let temp = tempfile::tempdir().unwrap();
    let disk = Spool::new(temp.path(), 8 << 20).unwrap();
    let ctx = Context::standalone();
    let (id, snapshot) = f.ui.cold_snapshot(0).unwrap();
    let archive = disk.freeze_snapshot(snapshot, None, 80 << 20, &ctx).unwrap();
    assert!(f.ready.set(archive).is_ok());
    f.paint.poll(&mut f.ui, &mut timing);
    assert!(f.paint.recovery_wake().is_none());
    assert_eq!(f.ui.history_bytes(), 0);
    assert_eq!(f.old.strong_count(), 0);
    assert_eq!(f.ui.waiting_for(false), Some(id));
    let mut retry = f.inbox.try_recv().unwrap();
    assert!(retry.retry && retry.end && !retry.parallel && retry.offset == 0);
    assert_eq!(retry.points, [point(0), point(1), point(2)]);
    assert_eq!(retry.up, Some(point(3)));
    assert_eq!(retry.gaps, [2]);
    f.paint.poll(&mut f.ui, &mut timing);
    assert!(f.inbox.try_recv().is_err());

    let (doc, preset, history) = *retry.init.take().unwrap();
    let mut worker = Editor::new(doc);
    assert!(begin(&mut worker, preset, history));
    worker.publish_raster_only();
    worker.recover_on_release();
    for (i, &p) in retry.points.iter().enumerate() {
        if retry.gaps.contains(&i) { worker.start_segment(); }
        worker.push(p);
    }
    assert!(commit(&mut worker, retry.up) && !worker.stroke_refused());
    let actual = worker.doc().current_plane().clone();
    f.paint.acknowledge(&mut f.ui, &mut timing, Packet {
        refused: false, work: None, id: retry.id, ack: retry.points.len(),
        pixels: actual.clone(), change: worker.take_change(),
        sealed: Some(true), completed: Instant::now(),
    });
    f.paint.poll(&mut f.ui, &mut timing);
    let next = f.inbox.try_recv().unwrap();
    assert!(!next.retry && next.points == [point(4)]);
    assert!(next.init.as_ref().unwrap().0.current_plane().same(&actual));
    f.paint.cancel(&mut f.ui);
    assert_eq!(f.paint.committed, 1);
    assert_eq!(f.ui.history_cursor(), 2);
    assert!(f.ui.undo() && f.ui.doc().current_plane().is_empty());
    let restored = f.cold.archive(id).unwrap().thaw(&ctx).unwrap();
    assert!(f.ui.resume_history(false, id, restored).unwrap());
    assert_eq!(f.ui.doc().current_plane().pixel(2, 4), HIDDEN);
    assert!(f.ui.redo() && f.ui.redo());
    assert!(f.ui.doc().current_plane().same(&actual));
}

#[test]
fn only_large_constrained_serial_replays_match_the_pending_plane() {
    for (depth, count, memory, compact, serial, size, pending) in [
        (Depth::Eight, LARGE, 512, true, true, 4096., true),
        (Depth::Sixteen, LARGE - 1, 512, true, true, 4096., true),
        (Depth::Sixteen, LARGE, 1024, true, true, 4096., true),
        (Depth::Sixteen, LARGE, 512, false, true, 4096., true),
        (Depth::Sixteen, LARGE, 512, true, false, 4096., true),
        (Depth::Sixteen, LARGE, 512, true, true, 2048., true),
        (Depth::Sixteen, LARGE, 512, true, true, 4096., false),
    ] {
        let mut f = Fixture::new(depth, count, memory, compact, serial);
        if !pending { f.paint.pending_park = None; }
        f.refuse(size);
        f.release();
        assert!(f.paint.recovery.is_none());
        let retry = f.inbox.try_recv().unwrap();
        assert!(retry.retry && retry.end);
        assert_eq!(retry.up, Some(point(3)));
    }
}

#[test]
fn expired_receipt_cannot_follow_a_replacement_or_consume_a_second_retry() {
    for replace in [false, true] {
        let mut f = Fixture::constrained();
        f.refuse(4096.);
        f.release();
        f.waiting();
        // An error retires the pending owner just like a cancelled spill.
        f.cold.pause();
        if replace {
            let id = f.ui.cold_snapshot(0).unwrap().0;
            let (new, _) = f.cold.staged_receipt(id);
            f.paint.pending_park = Some(new);
        }
        f.paint.resume_after_spill(&mut f.ui);
        let retry = f.inbox.try_recv().unwrap();
        assert!(retry.retry && retry.end && f.paint.recovery.is_none());
        let mut active = Some((retry.id, Editor::new(f.ui.raster_source())));
        let rejected = Lane::refused(&mut active, retry.points.len(), None);
        f.paint.acknowledge(&mut f.ui, &mut Timing::default(), rejected);
        assert!(f.paint.refused_contact && !f.paint.busy() && !f.ui.drawing());
        assert_eq!(f.ui.history_cursor(), 1);
        assert!(f.ui.undo());
        assert_eq!(f.ui.doc().current_plane().pixel(3, 1), HIDDEN);
    }
}

#[test]
fn absolute_deadline_cancellation_and_explicit_flush_never_depend_on_disk() {
    let mut f = Fixture::constrained();
    f.refuse(4096.);
    f.paint.cancel(&mut f.ui);
    assert!(!f.paint.busy() && f.paint.recovery.is_none() && !f.ui.drawing());
    assert!(f.inbox.try_recv().is_err());

    let mut f = Fixture::constrained();
    f.refuse(4096.);
    f.release();
    f.waiting();
    let original = f.paint.recovery.as_ref().unwrap().started;
    for _ in 0..4 { f.paint.dispatch(&f.ui); }
    assert_eq!(f.paint.recovery.as_ref().unwrap().started, original);
    f.paint.recovery.as_mut().unwrap().started = Some(Instant::now() - super::MAX_WAIT);
    assert_eq!(f.paint.recovery_wake(), Some(Duration::ZERO));
    f.paint.poll(&mut f.ui, &mut Timing::default());
    assert!(f.inbox.try_recv().unwrap().retry && f.paint.recovery.is_none());
    assert_eq!(f.ui.parked().count(), 0);

    let mut f = Fixture::constrained();
    f.refuse(4096.);
    f.release();
    f.waiting();
    f.paint.lane = Lane::spawn::<true, true>(Default::default());
    assert!(f.paint.worker_available());
    f.paint.finish_all(&mut f.ui, &mut Timing::default());
    assert_eq!(f.paint.committed, 1);
    assert!(!f.paint.busy() && f.paint.recovery.is_none() && !f.ui.drawing());
    assert_eq!(f.ui.parked().count(), 0);
    assert!(f.ui.undo() && f.ui.doc().current_plane().is_empty());
}

#[test]
fn page_recovery_belongs_to_a_real_release_and_shares_the_replay_deadline() {
    for (size, eligible) in [(2048., false), (4096., true)] {
        let mut f = Fixture::constrained();
        assert!(f.paint.start(&mut f.ui, spec(size), point(0)));
        let down = f.inbox.try_recv().unwrap();
        assert!(down.reclaim.is_none());
        f.release();
        let up = f.inbox.try_recv().unwrap();
        assert!(up.end && up.up == Some(point(3)));
        assert_eq!(up.reclaim.is_some(), eligible);
        if !eligible { continue; }
        let notice = up.reclaim.unwrap();
        assert!(!notice.wait_for_return(&up.ticket, Duration::ZERO));
        let start = notice.first_refusal().unwrap();
        let wait = super::Wait::eligible(&f.paint.trails[0], &f.ui, Some(&notice)).unwrap();
        assert_eq!(wait.started, Some(start));
        assert_eq!(f.ui.parked().count(), 0);
        assert_ne!(f.old.strong_count(), 0);
        drop(f.cold);
        // A failed or cancelled task only permits a new allocation.
        assert!(notice.wait_for_return(&up.ticket, Duration::ZERO));
        assert_ne!(f.old.strong_count(), 0);
        drop(f.paint);
        assert!(!notice.wait_for_return(&up.ticket, super::MAX_WAIT));
    }
}

#[test]
fn verified_receipt_must_be_adopted_before_the_worker_sees_room() {
    let mut f = Fixture::constrained();
    let (id, snapshot) = f.ui.cold_snapshot(0).unwrap();
    let temp = tempfile::tempdir().unwrap();
    let disk = Spool::new(temp.path(), 8 << 20).unwrap();
    let archive = disk.freeze_snapshot(snapshot, None, 80 << 20, &Context::standalone()).unwrap();
    let notice = f.paint.pending_park.clone().unwrap();
    let active = Arc::new(());
    let ticket = Arc::downgrade(&active);
    assert!(f.ready.set(archive).is_ok());
    assert!(!notice.wait_for_return(&ticket, Duration::ZERO));
    assert_ne!(f.old.strong_count(), 0);
    assert!(!f.paint.try_park(&mut f.ui));
    assert_eq!(f.old.strong_count(), 0);
    assert!(notice.wait_for_return(&ticket, Duration::ZERO));
    assert_eq!(f.ui.waiting_for(false), Some(id));
    assert!(f.cold.archive(id).is_some());
}
