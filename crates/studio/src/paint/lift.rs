//! Until a *queued second* packet starts, the producer can publish a
//! short suffix or a matching lift without forcing another full preview.
//! The down packet is never eligible. There are still at most two replies.
//! The immutable input log remains with the producer until acknowledgement.
use super::{Batch, InkPoint, PreviewSampler, Tool, Trail, pacing::Work};
use std::{sync::{Arc, Mutex}, time::Instant};

#[cfg(all(test, feature = "heap-trace", target_os = "linux"))]
mod trace;

// The ordinary first motion prefix matches Paint::point's four moves,
// including those already queued. Never bury it under a whole stroke.
const MAX_POINTS: usize = 4;
// Only a still-queued opening behind a slow down can grow past four,
// and only as far as the first independently sampled moving impression.
const FIRST_STAMP_LIMIT: usize = 8;
// A later prefix may follow one *already rendered* motion packet. Bound
// the queued work plus its real release at 32 moves on eligible material
// and large RGB contacts. Never wait for more points.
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Window {
    Short,
    FirstStamp,
    AfterMotion,
}

impl Window {
    // The larger first-motion window never extends the lift allowance.
    fn lift_limit(self) -> usize {
        if self == Self::AfterMotion { MAX_AFTER_MOTION } else { MAX_POINTS }
    }
}

#[derive(Clone)]
pub(super) struct Offer(Arc<Mutex<State>>, Window);

// Probe an already received, immutable prefix only. Empty control vectors
// and shared bitmap handles keep this clone independent of texture size.
// A long jump, a missed allocation or an unsupported recipe must not turn
// into unbounded preview work. In those cases keep the ordinary four moves.
fn first_stamp(t: &Trail, size: [u32; 2]) -> bool {
    let moves = t.points.len() - 1;
    let ordinary = moves == MAX_POINTS;
    let brush = &t.spec.brush;
    if brush.count != 1 || brush.sequence.is_some() || brush.dual.is_some()
        || brush.controls != Default::default() || brush.dynamics != Default::default()
        || brush.symmetry != mousedraw_ink::Symmetry::None || brush.airbrush_hz != 0.
        || brush.taper_start != 0. || brush.taper_end != 0. || brush.uses_liquid()
        || brush.paint_mode != Default::default()
    {
        return ordinary;
    }
    let mut marks = Vec::new();
    if marks.try_reserve_exact(1).is_err() { return ordinary; }
    let mut sampler = PreviewSampler::new(
        brush.clone(), t.spec.tool, t.spec.color, t.spec.seed, size,
    );
    for (i, &point) in t.points.iter().enumerate() {
        marks.clear();
        if !sampler.try_push_into(point, &mut marks, 1) { return ordinary; }
        if i == 0 {
            if marks.is_empty() { return ordinary; }
        } else if !marks.is_empty() {
            // Never swallow an earlier mark in order to reach a later one.
            return ordinary || i == moves;
        }
    }
    false
}

impl Offer {
    pub(super) fn queued(t: &Trail, compact_serial: bool, end: bool, constrained_16: bool) -> Option<Self> {
        // Only a lagging single writer working on a large textured contact
        // benefits from avoiding another full-resolution pigment prefix.
        if !t.initial_compact_serial || !compact_serial || end || t.retry || t.in_flight != 1 || t.sent == 0
            || t.spec.tool != Tool::Brush || t.spec.brush.size < 1024.
            || t.spec.brush.tip.is_none() || t.history.is_some() || !t.gaps.is_empty()
        {
            return None;
        }
        let b = &t.spec.brush;
        let rgb = constrained_16 && b.size >= 2048. && b.tip.as_ref()?.rgb().is_some();
        // A paper bitmap can project the terminal batch directly instead
        // of publishing another complete set of coverage and peak planes.
        // Keep its first movement on the ordinary short window. The worker
        // still has to confirm an earlier *visible* motion in take().
        let window = if t.sent > MAX_POINTS && (rgb || constrained_16 && b.size < 2048.
            && b.paint_mode == Default::default() && b.paper_enabled()
            && b.supports_coated_packets(t.spec.color))
        {
            Window::AfterMotion
        } else if rgb && t.sent == 1 && b.size >= 4096. {
            Window::FirstStamp
        } else {
            Window::Short
        };
        #[cfg(all(test, feature = "heap-trace", target_os = "linux"))]
        trace::queued(t, constrained_16, window);
        if t.points.len() - t.sent > window.lift_limit() { return None; }
        Some(Self(Arc::new(Mutex::new(State::Queued(t.sent))), window))
    }

    /// If the first move arrived alone behind a slow down, the writer may
    /// still be busy when the other native samples arrive. Publish exactly
    /// one motion extension. The worker is always free to take the original
    /// packet and never waits for a later sample or a probe to finish.
    pub(super) fn first_motion(t: &mut Trail, size: [u32; 2]) {
        let moves = t.points.len() - 1;
        if !(MAX_POINTS..=FIRST_STAMP_LIMIT).contains(&moves)
            || !(2..=MAX_POINTS + 1).contains(&t.sent) || t.sent >= t.points.len()
            || t.in_flight != 2 || t.ack != 0 || t.seal_sent || t.retry || !t.gaps.is_empty()
        {
            return;
        }
        let Some(offer) = &t.offer else { return; };
        if t.spec.brush.size < 2048. || t.spec.brush.tip.as_ref().and_then(|x| x.rgb()).is_none() {
            return;
        }
        if offer.1 == Window::FirstStamp {
            // The worker may win either before or during the probe.
            if !offer.0.try_lock().is_ok_and(|slot| matches!(*slot, State::Queued(1)))
                || !first_stamp(t, size)
            {
                return;
            }
        } else if moves != MAX_POINTS {
            return;
        }
        let mut points = Vec::new();
        if points.try_reserve_exact(moves).is_err() { return; }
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
        #[cfg(all(test, feature = "heap-trace", target_os = "linux"))]
        let _release = trace::release(t, compact_serial);
        let Some(offer) = t.offer.take() else { return false; };
        if !compact_serial || t.in_flight == 0 || t.seal_sent || t.retry || !t.gaps.is_empty() { return false; }
        let start = {
            let Ok(mut slot) = offer.0.try_lock() else { return false; };
            match &mut *slot {
                State::Queued(start) => *start,
                // No motion after the extension. Attach just the real up
                // without changing the publication instant of any point.
                State::Extended { points, up: last, .. }
                    if points.len() <= MAX_POINTS && last.is_none() && t.points.len() == t.sent => {
                    *last = Some(up);
                    t.seal_sent = true;
                    return true;
                }
                _ => return false,
            }
        };
        let input = &t.points[start..];
        if input.len() > offer.1.lift_limit() { return false; }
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
        #[cfg(all(test, feature = "heap-trace", target_os = "linux"))]
        let took = trace::start(batch);
        #[cfg(feature = "diagnostics")]
        let mut lift_suffix = None;
        let payload = batch.offer.take().map(|offer| {
            let mut slot = offer.0.lock().unwrap_or_else(|e| e.into_inner());
            // The opening extension itself supplies the first motion and
            // never includes a lift. Only a long *terminal* offer requires
            // proof that earlier motion has already changed real pixels.
            let next = if !moved && matches!(&*slot, State::Extended { points, up: Some(_), .. }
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
        }) = payload && (points.len() <= MAX_POINTS || moved || up.is_none()) {
            // The suffix has one publication time. Earlier points retain
            // the submission time of the immutable original packet.
            debug_assert!(!batch.end && batch.offset > 0 && batch.gaps.is_empty());
            debug_assert!(points.len() >= batch.points.len());
            #[cfg(feature = "diagnostics")]
            if points.len() > batch.points.len() {
                lift_suffix = Some((batch.offset + batch.points.len(), published));
            }
            batch.points = super::InputLog::Owned(points);
            batch.end = up.is_some();
            batch.up = up;
            #[cfg(test)]
            if std::env::var_os("MD_TEST_RECOVERY_COUNTS").is_some() {
                eprintln!("{}", if batch.end { "contact_joined_lift" } else { "contact_joined_motion" });
            }
        }
        #[cfg(all(test, feature = "heap-trace", target_os = "linux"))]
        if let Some((through, ns)) = took {
            trace::finish(batch, through, ns, moved);
        }
        Work {
            submitted: batch.submitted,
            started: Instant::now(),
            #[cfg(feature = "diagnostics")]
            lift_suffix,
        }
    }
}
