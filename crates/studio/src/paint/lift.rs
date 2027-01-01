//! If pen-up beats the start of a *queued second* expensive packet, the
//! same writer can consume a short packet and the final suffix in one pass.
//! The down packet is never eligible. There are still at most two replies.
//! The immutable input log remains with the producer until acknowledgement.
use super::{Batch, InkPoint, Tool, Trail, pacing::Work};
use std::{sync::{Arc, Mutex}, time::Instant};

// Ordinary motion keeps Paint::point's four-sample limit. If the pen
// has already lifted during a very large down stamp under severe memory
// pressure, a *still queued* color pass can consume a bounded suffix.
// The down stamp is always delivered first. No in-progress packet,
// confirmed motion, long input log or lifted interval is eligible.
const MAX_POINTS: usize = 4;
const TIGHT_COLOR_POINTS: usize = 48;

enum State {
    Queued(usize),
    Final {
        points: Vec<InkPoint>,
        up: InkPoint,
        #[cfg(feature = "diagnostics")]
        published: Instant,
    },
    Started,
}

#[derive(Clone)]
pub(super) struct Offer(Arc<Mutex<State>>);

impl Offer {
    pub(super) fn queued(t: &Trail, compact_serial: bool, end: bool) -> Option<Self> {
        // Only a lagging single writer working on a large textured contact
        // benefits from avoiding another full-resolution pigment prefix.
        if !t.initial_compact_serial || !compact_serial || end || t.retry || t.in_flight != 1 || t.sent == 0
            || t.points.len() - t.sent > MAX_POINTS
            || t.spec.tool != Tool::Brush || t.spec.brush.size < 1024.
            || t.spec.brush.tip.is_none() || t.history.is_some() || !t.gaps.is_empty()
        {
            return None;
        }
        Some(Self(Arc::new(Mutex::new(State::Queued(t.sent)))))
    }

    // Never wait on the worker. If ink has already started, memory is
    // tight, or a pen resumed after a lifted interval, use normal dispatch.
    pub(super) fn seal(t: &mut Trail, up: InkPoint, compact_serial: bool,
                       tight_color: impl FnOnce() -> bool) -> bool {
        let Some(offer) = t.offer.take() else { return false; };
        if !compact_serial || t.in_flight == 0 || t.seal_sent || t.retry || !t.gaps.is_empty() { return false; }
        let start = {
            let Ok(slot) = offer.0.try_lock() else { return false; };
            let State::Queued(start) = *slot else { return false; };
            start
        };
        let input = &t.points[start..];
        if input.len() > MAX_POINTS && !(input.len() <= TIGHT_COLOR_POINTS
            && start == 1 && t.ack == 0 && t.in_flight == 2
            && t.spec.brush.size >= 2048. && tight_color())
        {
            return false;
        }
        let mut points = Vec::new();
        if points.try_reserve_exact(input.len()).is_err() { return false; }
        points.extend_from_slice(input);
        // No allocation or copying occurs under the worker's gate.
        let Ok(mut slot) = offer.0.try_lock() else { return false; };
        if !matches!(*slot, State::Queued(_)) { return false; }
        *slot = State::Final {
            points,
            up,
            #[cfg(feature = "diagnostics")]
            published: Instant::now(),
        };
        t.sent = t.points.len();
        t.seal_sent = true;
        true
    }

    pub(super) fn start(batch: &mut Batch) -> Work {
        #[cfg(feature = "diagnostics")]
        let mut lift_suffix = None;
        let payload = batch.offer.take().map(|offer| {
            let mut slot = offer.0.lock().unwrap_or_else(|e| e.into_inner());
            std::mem::replace(&mut *slot, State::Started)
        });
        if let Some(State::Final {
            points,
            up,
            #[cfg(feature = "diagnostics")]
            published,
        }) = payload {
            debug_assert!(!batch.end && batch.offset > 0 && batch.gaps.is_empty());
            debug_assert!(points.len() >= batch.points.len());
            #[cfg(feature = "diagnostics")]
            if points.len() > batch.points.len() {
                lift_suffix = Some((batch.offset + batch.points.len(), published));
            }
            batch.points = points;
            batch.end = true;
            batch.up = Some(up);
            #[cfg(test)]
            if std::env::var_os("MD_TEST_RECOVERY_COUNTS").is_some() {
                eprintln!("contact_joined_lift");
            }
        }
        Work {
            submitted: batch.submitted,
            started: Instant::now(),
            #[cfg(feature = "diagnostics")]
            lift_suffix,
        }
    }
}
