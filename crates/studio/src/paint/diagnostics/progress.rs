//! The paint worker acknowledges a prefix of the raw point log. A preview
//! can reach the screen before the corresponding raster batch completes,
//! and a batch can consume points without changing any tile. This queue
//! therefore has an independent lifetime from the presentation probes.
use super::{Lane, WAITERS};
use crate::paint::pacing::Work;
use std::{collections::VecDeque, time::Instant};

struct Receipt {
    through: usize,
    received: Instant,
    down: bool,
}

#[derive(Default)]
pub(super) struct Progress(VecDeque<Receipt>);

impl Progress {
    pub(super) fn receive(&mut self, row:&mut Lane, through:usize, received:Instant, down:bool) {
        if self.0.len()==WAITERS {
            // Retain the first press until acknowledged, then the most
            // recent motions. Never trim or delay the real input stream.
            let keep_down=self.0.front().is_some_and(|p|p.down);
            self.0.remove(usize::from(keep_down));
            row.point_progress_dropped+=1;
        }
        self.0.push_back(Receipt { through, received, down });
        row.point_progress_peak=row.point_progress_peak.max(self.0.len());
    }

    // Called just before acknowledge on the owner thread. A "through" value
    // is one past a point's zero-based index; do not time an unrelated gap
    // or let a no-movement seal account for its last point twice.
    pub(super) fn dispatched(&self, row: &mut Lane, covered: &std::ops::Range<usize>,
                             work: Work, completed: Instant) {
        if work.submitted > work.started || work.started > completed || covered.is_empty() {
            return;
        }
        for p in &self.0 {
            if p.through > covered.end { break; }
            if p.through <= covered.start { continue; }
            // The writer starts once. Only receipts beyond the originally
            // queued prefix use the successful publication of the lift tail.
            let submitted = match work.lift_suffix {
                Some((through, at)) if p.through > through => {
                    if at < work.submitted || at > work.started { break; }
                    at
                }
                _ => work.submitted,
            };
            if p.received <= submitted {
                row.point_dispatch.measure(p.received, submitted);
                row.point_start.measure(p.received, work.started);
            }
        }
    }

    // Only the first acknowledgement of a point is eligible. Later replays,
    // including the seal at an unchanged prefix, cannot reclassify the point.
    pub(super) fn acknowledge(&mut self,row:&mut Lane,through:usize,computed:Instant,adopted:Instant,dirty:bool) {
        while self.0.front().is_some_and(|p|p.through<=through) {
            let point=self.0.pop_front().unwrap();
            if point.received>computed || computed>adopted {
                // Do not manufacture zero-duration successes or give the
                // two histograms different sample populations.
                row.point_progress_dropped+=1;
                continue;
            }
            row.point_worker.measure(point.received,computed);
            row.point_adoption.measure(point.received,adopted);
            if dirty { row.point_dirty_batch+=1; } else { row.point_clean_batch+=1; }
        }
    }

    pub(super) fn discard(&mut self,row:&mut Lane) {
        row.point_progress_dropped+=self.0.len() as u64;
        self.0.clear();
    }
}
