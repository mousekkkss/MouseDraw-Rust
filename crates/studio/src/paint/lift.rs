//! Until a *queued second* packet starts, the producer can publish a
//! short suffix or a matching lift without forcing another full preview.
//! The down packet is never eligible. There are still at most two replies.
//! The immutable input log remains with the producer until acknowledgement.
use super::{Batch, InkPoint, Tool, Trail, pacing::Work};
use std::{sync::{Arc, Mutex}, time::Instant};

// A queued first motion prefix is the only feedback for a large bitmap
// brush. Never bury it under a whole stroke. Match Paint::point's four
// moves, including those already queued. The hardware up is separate.
const MAX_POINTS: usize = 4;
// A later prefix may follow one *already rendered* motion packet. On
// very large RGB contacts only, bound that queued work plus its real
// release at 32 moves. Never hold up a worker to wait for more points.
const MAX_AFTER_MOTION: usize = 32;

enum State {
    Queued(usize),
    Extended {
        points: Vec<InkPoint>,
        up: Option<InkPoint>,
        #[cfg(feature = "diagnostics")]
        published: Instant,
    },
    Started,
    PrefixOnly,
}

#[derive(Clone)]
pub(super) struct Offer(Arc<Mutex<State>>, usize);

impl Offer {
    pub(super) fn queued(t: &Trail, compact_serial: bool, end: bool, constrained_rgb16: bool) -> Option<Self> {
        // Only a lagging single writer working on a large textured contact
        // benefits from avoiding another full-resolution pigment prefix.
        if !t.initial_compact_serial || !compact_serial || end || t.retry || t.in_flight != 1 || t.sent == 0
            || t.spec.tool != Tool::Brush || t.spec.brush.size < 1024.
            || t.spec.brush.tip.is_none() || t.history.is_some() || !t.gaps.is_empty()
        {
            return None;
        }
        let max = if constrained_rgb16 && t.sent > MAX_POINTS
            && t.spec.brush.size >= 2048. && t.spec.brush.tip.as_ref()?.rgb().is_some()
        {
            MAX_AFTER_MOTION
        } else { MAX_POINTS };
        if t.points.len() - t.sent > max { return None; }
        Some(Self(Arc::new(Mutex::new(State::Queued(t.sent))), max))
    }

    /// If the first move arrived alone behind a slow down, the writer may
    /// still be busy when the other native samples arrive. Publish exactly
    /// one normal motion packet as soon as it is available. Never wait to
    /// collect it, or grow a packet that has already started.
    pub(super) fn first_motion(t: &mut Trail) {
        if t.points.len() != 1 + MAX_POINTS || !(2..=MAX_POINTS).contains(&t.sent)
            || t.in_flight != 2 || t.ack != 0 || t.seal_sent || t.retry || !t.gaps.is_empty()
        {
            return;
        }
        let Some(offer) = &t.offer else { return; };
        if t.spec.brush.size < 2048. || t.spec.brush.tip.as_ref().and_then(|x| x.rgb()).is_none() {
            return;
        }
        let mut points = Vec::new();
        if points.try_reserve_exact(MAX_POINTS).is_err() { return; }
        points.extend_from_slice(&t.points[1..]);
        let Ok(mut slot) = offer.0.try_lock() else { return; };
        if !matches!(*slot, State::Queued(1)) { return; }
        *slot = State::Extended {
            points,
            up: None,
            #[cfg(feature = "diagnostics")]
            published: Instant::now(),
        };
        t.sent = t.points.len();
    }

    // Never wait on the worker. If ink has already started, memory is
    // tight, or a pen resumed after a lifted interval, use normal dispatch.
    pub(super) fn seal(t: &mut Trail, up: InkPoint, compact_serial: bool) -> bool {
        let Some(offer) = t.offer.take() else { return false; };
        if !compact_serial || t.in_flight == 0 || t.seal_sent || t.retry || !t.gaps.is_empty() { return false; }
        let start = {
            let Ok(mut slot) = offer.0.try_lock() else { return false; };
            match &mut *slot {
                State::Queued(start) => *start,
                // No motion after the extension. Attach just the real up
                // without changing the publication instant of any point.
                State::Extended { up: last, .. } if last.is_none() && t.points.len() == t.sent => {
                    *last = Some(up);
                    t.seal_sent = true;
                    return true;
                }
                _ => return false,
            }
        };
        let input = &t.points[start..];
        if input.len() > offer.1 { return false; }
        let mut points = Vec::new();
        if points.try_reserve_exact(input.len()).is_err() { return false; }
        points.extend_from_slice(input);
        // No allocation or copying occurs under the worker's gate.
        let Ok(mut slot) = offer.0.try_lock() else { return false; };
        if !matches!(*slot, State::Queued(_)) { return false; }
        *slot = State::Extended {
            points,
            up: Some(up),
            #[cfg(feature = "diagnostics")]
            published: Instant::now(),
        };
        drop(slot);
        // Until a long handoff is taken, the next FIFO reply might be
        // the terminal one. A declined handoff can be consumed in layout.
        if input.len() > MAX_POINTS { t.offer = Some(offer); }
        t.sent = t.points.len();
        t.seal_sent = true;
        true
    }

    pub(super) fn prefix_only(&self) -> bool {
        self.0.try_lock().is_ok_and(|slot| matches!(*slot, State::PrefixOnly))
    }

    #[cfg(test)]
    pub(super) fn start(batch: &mut Batch) -> Work {
        Self::take(batch, false)
    }

    pub(super) fn take(batch: &mut Batch, moved: bool) -> Work {
        #[cfg(feature = "diagnostics")]
        let mut lift_suffix = None;
        let payload = batch.offer.take().map(|offer| {
            let mut slot = offer.0.lock().unwrap_or_else(|e| e.into_inner());
            let next = if !moved && matches!(&*slot, State::Extended { points, .. }
                if points.len() > MAX_POINTS)
            {
                State::PrefixOnly
            } else { State::Started };
            std::mem::replace(&mut *slot, next)
        });
        if let Some(State::Extended {
            points,
            up,
            #[cfg(feature = "diagnostics")]
            published,
        }) = payload && (points.len() <= MAX_POINTS || moved) {
            // No changed motion before this long packet? Leave its
            // original prefix intact. The last unsealed reply restores
            // normal dispatch of the remaining samples and hardware up.
            debug_assert!(!batch.end && batch.offset > 0 && batch.gaps.is_empty());
            debug_assert!(points.len() >= batch.points.len());
            #[cfg(feature = "diagnostics")]
            if points.len() > batch.points.len() {
                lift_suffix = Some((batch.offset + batch.points.len(), published));
            }
            batch.points = points;
            batch.end = up.is_some();
            batch.up = up;
            #[cfg(test)]
            if std::env::var_os("MD_TEST_RECOVERY_COUNTS").is_some() {
                eprintln!("{}", if batch.end { "contact_joined_lift" } else { "contact_joined_motion" });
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
