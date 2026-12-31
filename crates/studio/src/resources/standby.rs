//! Bounded, cancelable idle work. Announce a wake only after the user
//! stops moving, and stop waking altogether once the directory is exhausted.
use super::{Desk, MIB, Priority, Scheduler, Ticket};
use mousedraw_canvas::history::standby::{Cursor, Packed};
use std::time::Duration;

#[derive(Default)]
pub(super) struct Standby {
    state: Option<(u64, u64, bool)>,
    cursor: Cursor,
    task: Option<Ticket<Packed>>,
    due: Option<f64>,
}

impl Standby {
    pub(super) fn wake(&self, ctx: &egui::Context, now: f64) {
        if let Some(at) = self.due {
            ctx.request_repaint_after(Duration::from_secs_f64((at - now).clamp(0.01, 1.)));
        }
    }
}

impl Desk {
    pub(super) fn poll_standby(&mut self, pool: &Scheduler, interactive: bool, low: bool) {
        let compact = self.resources.compact();
        let busy = self.resources.adaptive.defer_reclaim(compact, self.memory.map_or(0, |m| m.0));
        let scan = &mut self.resources.standby;
        let state = (self.projects.current.key, self.editor.revision(), compact);
        if scan.state != Some(state) {
            if scan.state.is_some_and(|(key, _, _)| key != state.0) {
                scan.cursor = Cursor::default();
            }
            scan.state = Some(state);
            scan.task = None;
            scan.due = None;
            scan.cursor.restart(compact);
        }
        if interactive || busy || low || self.gallery.open || !self.raw.focused
            || self.thermal.is_some_and(|x| x >= 3)
        {
            // A queued scan may hold the previous root. Release it on a new
            // stroke, without waiting for any worker or changing the layer.
            scan.task = None;
            scan.due = None;
            return;
        }
        if let Some(work) = &mut scan.task {
            if let Some(result) = work.try_take() {
                scan.task = None;
                if let Ok(batch) = result {
                    scan.cursor.adopt(&mut self.editor, batch);
                    scan.due = Some(self.now + 0.05);
                } else {
                    scan.due = Some(self.now + 1.);
                }
            }
            return;
        }
        if scan.cursor.finished(self.editor.doc()) {
            scan.due = None;
            return;
        }
        if self.now < *scan.due.get_or_insert(self.now + 1.) {
            return;
        }
        if self.resources.cold.busy() || self.projects.current.io.busy() {
            scan.due = Some(self.now + 0.55);
            return;
        }
        let Some(candidate) = scan.cursor.next(&self.editor) else {
            scan.due = (!scan.cursor.finished(self.editor.doc())).then_some(self.now + 0.12);
            return;
        };
        // Up to 48 pages of at most 96 KiB (RGB16) plus the directory
        // and replacement map. No file access or active renderer wait.
        match pool.submit(Priority::Idle, 5 * MIB, move |ctx| {
            candidate.run(|| ctx.checkpoint())
        }) {
            Ok(task) => {
                scan.task = Some(task);
                // The scheduler wakes this desk when the result is ready.
                scan.due = None;
            }
            Err(_) => scan.due = Some(self.now + 1.),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mousedraw_canvas::{Depth, Document, Editor, tiles::BYTES};
    use std::time::Instant;

    #[test]
    fn only_safe_idle_reclamation_is_allowed_when_memory_is_limited() {
        use crate::Event;
        let mut d = Desk::new(Default::default(), true, None);
        d.gallery.open = false;
        d.raw.focused = true;
        let mut doc = Document::new(512, 512, Depth::Sixteen).unwrap();
        doc.active_mut().visible = false;
        doc.active_mut().pixels.row_mut(0, 0, 512)[0] = [31, 17, 9, 1];
        d.editor = Editor::new(doc);
        let mut sample = |available_mib, low, saving, warm| {
            d.now += 3.;
            d.event(Event::MemoryBudget { available_mib, total_mib: 512, low });
            d.event(Event::PowerSaver(saving));
            d.event(Event::ThermalLevel(warm));
            d.poll_resources();
            assert!(d.resources.adaptive.busy());
            d.resources.standby.due.is_some()
        };
        assert!(!sample(140, false, false, 0));
        assert!(!sample(220, true, false, 0));
        assert!(!sample(220, false, true, 0));
        assert!(!sample(220, false, false, 2));
        // MemoryPressure keeps the OS warning active for 15 seconds.
        assert!(!sample(220, false, false, 0));
        assert!(!sample(220, false, false, 0));
        assert!(sample(220, false, false, 0));
    }

    #[test]
    fn compression_yields_to_input_and_stops_scheduling_after_covering_the_directory() {
        let mut d = Desk::new(Default::default(), true, None);
        d.gallery.open = false;
        d.raw.focused = true;
        let mut doc = Document::new(512, 512, Depth::Sixteen).unwrap();
        doc.active_mut().visible = false;
        doc.active_mut().pixels.row_mut(0, 0, 512)[0] = [42, 6, 3, 0];
        d.editor = Editor::new(doc);
        let pool = d.resources.queue().unwrap();
        let size = |d: &Desk| d.editor.doc().active_layer().pixels.tile([0, 0]).unwrap().buffer_bytes();
        d.poll_standby(&pool, false, false);
        assert!(d.resources.standby.due.is_some());
        d.now = 1.1;
        d.poll_standby(&pool, false, false);
        assert!(d.resources.standby.task.is_some());
        d.poll_standby(&pool, true, false);
        assert!(d.resources.standby.task.is_none());
        assert_eq!(size(&d), BYTES);
        for busy in [true, false] {
            d.thermal = (!busy).then_some(3);
            d.poll_standby(&pool, false, busy);
            assert!(d.resources.standby.due.is_none());
        }
        d.thermal = None;
        let start = Instant::now();
        loop {
            d.now += 0.3;
            d.poll_standby(&pool, false, false);
            if d.resources.standby.task.is_none() && d.resources.standby.due.is_none() {
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(8));
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(size(&d) < BYTES / 10);
        assert_eq!(d.editor.doc().active_layer().pixels.pixel(0, 0), [42, 6, 3, 0]);
        assert_eq!(d.editor.revision(), 0);
        assert!(!d.editor.unsaved());
        d.now += 99.;
        d.poll_standby(&pool, false, false);
        assert!(d.resources.standby.due.is_none());
    }
}
