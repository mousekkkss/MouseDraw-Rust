//! If pen-up beats the start of a *queued second* expensive packet, the
//! same writer can consume that packet and the final suffix in one pass.
//! The down packet is never eligible. There are still at most two replies.
//! The immutable input log remains with the producer until acknowledgement.
use super::{Batch, InkPoint, Tool, Trail};
use std::sync::{Arc, Mutex};

enum State {
    Queued(usize),
    Final(Vec<InkPoint>, InkPoint),
    Started,
}

#[derive(Clone)]
pub(super) struct Offer(Arc<Mutex<State>>);

impl Offer {
    pub(super) fn queued(t: &Trail, compact_serial: bool, end: bool) -> Option<Self> {
        // Only a lagging single writer working on a large textured contact
        // benefits from avoiding another full-resolution pigment prefix.
        if !compact_serial || end || t.retry || t.in_flight != 1 || t.sent == 0
            || t.spec.tool != Tool::Brush || t.spec.brush.size < 1024.
            || t.spec.brush.tip.is_none() || t.history.is_some() || !t.gaps.is_empty()
        {
            return None;
        }
        Some(Self(Arc::new(Mutex::new(State::Queued(t.sent)))))
    }

    // Never wait on the worker. If ink has already started, memory is
    // tight, or a pen resumed after a lifted interval, use normal dispatch.
    pub(super) fn seal(t: &mut Trail, up: InkPoint) -> bool {
        let Some(offer) = t.offer.take() else { return false; };
        if t.in_flight == 0 || t.seal_sent || t.retry || !t.gaps.is_empty() { return false; }
        let start = {
            let Ok(slot) = offer.0.try_lock() else { return false; };
            let State::Queued(start) = *slot else { return false; };
            start
        };
        let input = &t.points[start..];
        if input.len() > 256 { return false; }
        let mut points = Vec::new();
        if points.try_reserve_exact(input.len()).is_err() { return false; }
        points.extend_from_slice(input);
        // No allocation or copying occurs under the worker's gate.
        let Ok(mut slot) = offer.0.try_lock() else { return false; };
        if !matches!(*slot, State::Queued(_)) { return false; }
        *slot = State::Final(points, up);
        t.sent = t.points.len();
        t.seal_sent = true;
        true
    }

    pub(super) fn start(batch: &mut Batch) {
        let Some(offer) = batch.offer.take() else { return; };
        let mut slot = offer.0.lock().unwrap_or_else(|e| e.into_inner());
        let payload = std::mem::replace(&mut *slot, State::Started);
        drop(slot);
        if let State::Final(points, up) = payload {
            debug_assert!(!batch.end && batch.offset > 0 && batch.gaps.is_empty());
            debug_assert!(points.len() >= batch.points.len());
            batch.points = points;
            batch.end = true;
            batch.up = Some(up);
            #[cfg(test)]
            if std::env::var_os("MD_TEST_RECOVERY_COUNTS").is_some() {
                eprintln!("contact_joined_lift");
            }
        }
    }
}
