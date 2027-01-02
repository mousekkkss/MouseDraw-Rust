//! Input never waits for a raster job or for a GPU readback.
//! One writer owns the high-precision brush. All raw samples remain available
//! until acknowledgement, so a lost worker can restart from its input.
#[cfg(feature="diagnostics")]
pub(crate) mod diagnostics;
mod pacing;
mod lift;
mod recovery;
mod input;
use input::InputLog;
use mousedraw_canvas::{Change, Document, Editor, InkPoint, StrokeSpec, Tiles, Tool, rgba8};
use mousedraw_canvas::history::HistoryInk;
use mousedraw_ink::{Dab, PreviewSampler};
use std::{
    cell::Cell,
    collections::VecDeque,
    sync::mpsc::{Receiver, SyncSender, TryRecvError, TrySendError, sync_channel},
    time::{Duration, Instant},
};

// Even when the pen stays down, a motion estimate must disappear once the
// last observation is old. Never refresh this deadline just by rendering.
const PREDICTION_LIFETIME: Duration = Duration::from_millis(16);
const PREFIX_LIMIT: usize = 1536;
// Also bound stamp trains which do not depend on their covering prefix.
// A single fast jump can contain thousands of particle groups at low zoom.
const STAMP_LIMIT: usize = 4096;

#[derive(Default)]
struct DisplayInk {
    preview: bool,
    predict: bool,
    // A partially opaque deposit depends on the whole covering prefix.
    // Never reuse an arbitrary suffix as its opacity or flow history.
    full_prefix: bool,
    budget: usize,
    frozen: bool,
    // The worker revises a directional eraser's down group when a tangent
    // becomes known. Never blend the revised prefix over its provisional one.
    opening: Option<InkPoint>,
    turn_ack: usize,
    expires: Option<Instant>,
    first_preview: Cell<Option<Instant>>,
    sampler: Option<PreviewSampler>,
    dabs: Vec<Dab>,
    ends: VecDeque<usize>,
    // Sample numbers are absolute in the worker and diagnostics; release
    // old preview boundaries without renumbering the retained point log.
    first_sample: usize,
    discarded: usize,
}
impl DisplayInk {
    fn new(spec: &StrokeSpec, doc: &Document, point: InkPoint) -> Self {
        let layer = doc.active_layer();
        let brush = &spec.brush;
        let opaque = spec.tool == Tool::Brush
            && spec.color[3] == u16::MAX
            && brush.opacity == 1.
            && brush.continuous(spec.tool)
            && brush.hardness == 1.
            && layer.opacity == u16::MAX
            && layer.fill_opacity == u16::MAX;
        let transfer = spec.tool == Tool::Brush
            && spec.color[3] == u16::MAX
            && layer.opacity == u16::MAX
            && layer.fill_opacity == u16::MAX
            && !layer.alpha_lock
            && brush.stable_transfer();
        let full_prefix = transfer || (spec.tool == Tool::Eraser && !brush.continuous(spec.tool)
            && (brush.opacity < 1. || brush.dynamic_ceiling()));
        // The ordinary partially transparent pen stays on worker pixels.
        // Advanced transfer uses only the increment over the visible prefix.
        // A primary-only preview would paint an extra coat in the holes
        // left by a separately spaced second tip. Stream actual worker tiles.
        let preview = !brush.independent_dual()
            && (spec.tool != Tool::Brush || brush.ink_mode() == brush.paint_mode)
            && (spec.tool != Tool::Smudge || !brush.requires_smudge_tiles())
            && !brush.has_deposition(spec.tool)
            && !brush.path_geometry(spec.tool)
            && !brush.moving_paper()
            && !brush.tilted_paper()
            && !brush.prepared_paper_required()
            && (spec.tool != Tool::Brush || opaque || transfer)
            && brush.symmetry == mousedraw_ink::Symmetry::None
            && !doc.edit_mask
            && doc.selection.is_none()
            && layer.mask.is_none()
            && mousedraw_preview::supports_backdrop(doc)
            && !layer.clip
            && layer.blend == mousedraw_canvas::Blend::Normal
            && doc
                .layers
                .iter()
                .rev()
                .find(|l| l.visible)
                .is_some_and(|l| l.id == doc.active);
        let predict =
            preview && opaque && !layer.alpha_lock && brush.ink_mode() == Default::default();
        let sampler = if preview {
            let mut local = brush.clone();
            if (local.has_procedural() || local.has_head_profile()) && !local.attach_prepared() {
                return Self::default();
            }
            Some(PreviewSampler::new(
                local,
                spec.tool,
                spec.color,
                spec.seed,
                doc.dimensions(),
            ))
        } else {
            None
        };
        let mut line = Self {
            preview,
            predict,
            full_prefix,
            budget: if full_prefix {PREFIX_LIMIT}
                else if preview && !brush.continuous(spec.tool) {STAMP_LIMIT}
                else {0},
            frozen:false,
            opening:sampler.as_ref().is_some_and(PreviewSampler::needs_opening_direction)
                .then_some(point),
            turn_ack:0,
            expires: None,
            first_preview: Cell::new(None),
            sampler,
            dabs: Vec::new(),
            ends: VecDeque::new(),
            first_sample: 0,
            discarded: 0,
        };
        line.point(point);
        line
    }
    fn orient(&mut self,p:InkPoint,release:bool) {
        let (Some(first),Some(sampler))=(self.opening,&mut self.sampler) else{return;};
        match sampler.orient_opening(first,p,release,&mut self.dabs) {
            Some(false)=>{}
            Some(true) if self.ends.front().copied()==Some(self.dabs.len())=>{
                self.turn_ack=self.first_sample+self.ends.len()+1;
                self.opening=None;
            }
            // Timed spray histories and length-dependent releases may
            // need more than a single group. Leave them to the worker.
            _=>*self=Self::default(),
        }
    }
    fn ready(&self,ack:usize)->bool {
        self.preview && (ack==0 || ack>=self.turn_ack)
    }
    fn point(&mut self, p: InkPoint) {
        if !self.preview || self.frozen {
            return;
        }
        if self.opening.is_some() && !self.ends.is_empty() {
            self.orient(p,false);
            if !self.preview {return;}
        }
        if let Some(sampler) = &mut self.sampler {
            if self.budget==0 {
                sampler.push_into(p, &mut self.dabs);
            } else if !sampler.try_push_into(p,&mut self.dabs,self.budget) {
                self.stop_sampling();
                return;
            }
            if self.predict {
                self.expires = Some(Instant::now() + PREDICTION_LIFETIME);
                self.first_preview.set(None);
            }
        }
        self.ends.push_back(self.discarded + self.dabs.len());
    }
    fn predict_until(&self, now: Instant, hz: f32, out: &mut Vec<Dab>) -> Option<Instant> {
        let deadline = self.expires.filter(|&d| d > now)?;
        let len = out.len();
        let sampler = self.sampler.as_ref()?;
        let half_frame = (500_000. / hz.clamp(30., 240.)) as u64;
        // Freeze the age on first presentation. A worker wake with no
        // new motion must not cause the forecast to drift forward.
        let at = self.first_preview.get().unwrap_or(now);
        self.first_preview.set(Some(at));
        let age = PREDICTION_LIFETIME.saturating_sub(deadline.saturating_duration_since(at));
        let us = age.as_micros() as u64;
        // Add at most 4 ms and withdraw the extra lead for stale samples.
        let extra = if sampler.steady_motion() {
            us.min(half_frame).min(4_000).min(12_000u64.saturating_sub(us))
        } else { 0 };
        sampler.predict_into(half_frame + extra, out);
        (out.len() > len).then_some(deadline)
    }
    fn confirmed(&self, ack: usize) -> usize {
        if !self.preview || ack <= self.first_sample {
            return 0;
        }
        // A suspended sampler has no entries for later raw observations.
        self.ends.get(ack-self.first_sample-1).or_else(||self.ends.back()).copied().unwrap_or(0)
            .saturating_sub(self.discarded)
            .min(self.dabs.len())
    }
    fn trim(&mut self, ack: usize) {
        if ack>=self.turn_ack {self.turn_ack=0;}
        let n = self.confirmed(ack);
        if self.frozen && n==self.dabs.len() {
            *self=Self::default();
            return;
        }
        // Keep the most recent acknowledgement, including zero-dab
        // observations, for tails drawn while no new sample is available.
        let drop = ack.saturating_sub(self.first_sample + 1).min(self.ends.len().saturating_sub(1));
        if drop >= 512 && self.opening.is_none() {
            self.ends.drain(..drop);
            self.first_sample += drop;
        }
        if n > PREFIX_LIMIT {
            if self.full_prefix {
                *self = Self::default();
                return;
            }
            let drop = n - 128;
            self.dabs.drain(..drop);
            self.discarded += drop;
        }
    }
    fn stop_sampling(&mut self) {
        if self.full_prefix || self.dabs.is_empty() {
            // An incomplete transfer has no trustworthy opacity history.
            *self = Self::default();
        } else {
            // Retain already displayed complete groups until the worker
            // covers them, so the stroke does not blink backwards.
            self.sampler=None;
            self.frozen=true;
            self.predict=false;
            self.opening=None;
            self.expires=None;
        }
    }
    fn history<'a>(&self, complete: &'a [Dab]) -> &'a [Dab] {
        if self.full_prefix {
            complete
        } else {
            &complete[complete.len().saturating_sub(128)..]
        }
    }
    fn seal(&mut self, up: Option<InkPoint>) {
        self.expires = None;
        if self.opening.is_some() && let Some(up)=up {self.orient(up,true);}
        self.opening=None;
        if let Some(sampler) = self.sampler.take() {
            if self.budget!=0 {
                if !sampler.try_finish_into(up,&mut self.dabs,self.budget) {
                    self.stop_sampling();
                }
            } else if let Some(raw) = up {
                sampler.finish_at_into(raw, &mut self.dabs);
            } else {
                sampler.finish_into(&mut self.dabs);
            }
        }
    }
}
use crate::{View, timing::Timing};

fn commit(editor: &mut Editor, up: Option<InkPoint>) -> bool {
    match up {
        Some(raw) => editor.end_at(raw),
        None => editor.end(),
    }
}

fn begin(editor:&mut Editor,spec:StrokeSpec,history:Option<HistoryInk>)->bool{
    match history{None=>editor.begin(spec),Some(source)=>editor.begin_history(spec,source)}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Opening {
    Off,
    Shared,
    Budgeted,
}

fn budgeted_rgb(doc: &Document, spec: &StrokeSpec) -> bool {
    doc.depth == mousedraw_canvas::Depth::Sixteen && unmasked_wide_rgb(doc, spec)
}

fn unmasked_wide_rgb(doc: &Document, spec: &StrokeSpec) -> bool {
    let brush = &spec.brush;
    if brush.size != 4096.
        || spec.tool != Tool::Brush || doc.edit_mask || doc.selection.is_some()
        || brush.paint_mode != Default::default()
        || !brush.tip.as_ref().is_some_and(|tip| tip.rgb().is_some())
    {
        return false;
    }
    let layer = doc.active_layer();
    layer.mask.is_none() && !layer.alpha_lock && brush.supports_coated_packets(spec.color)
}

// A normal parallel writer cannot use the exact A16 union over the
// immutable input. Only switch ownership at down, on a constrained
// plane large enough to displace the two ordinary full-color writers.
fn compact_coat(doc: &Document, spec: &StrokeSpec) -> bool {
    use mousedraw_ink::{PaintMode, blend::Blend};
    let b = &spec.brush;
    if b.size != 4096. || doc.depth != mousedraw_canvas::Depth::Sixteen
        || spec.tool != Tool::Brush || doc.edit_mask || doc.selection.is_some()
        || doc.active_layer().pixels.len() < 512
    {
        return false;
    }
    if b.paint_mode == PaintMode::default() {
        return b.paper_enabled() && budgeted_rgb(doc, spec);
    }
    let layer = doc.active_layer();
    b.paint_mode == PaintMode::Color(Blend::Multiply)
        && b.tip.as_ref().is_some_and(|tip| tip.rgb().is_none())
        && b.texture.is_some() && b.texture_strength > 0. && !b.dynamic_ceiling()
        && layer.mask.is_none() && !layer.alpha_lock && b.supports_coated_packets(spec.color)
}

// A second constrained Multiply often sees only a mono alpha plane.
// Keep that fast case unchanged. Once two full-colour partitions would
// compete with an already large base, let each owner keep exact A16
// weights. Inspect only existing views on the worker, never decode, wait
// for a page or traverse an unbounded layer at the point of contact.
fn partition_weights(doc: &Document, spec: &StrokeSpec) -> bool {
    spec.brush.paint_mode != Default::default() && compact_coat(doc, spec)
        && doc.current_plane().len() >= 768
        && doc.current_plane().iter().take(1536)
            .filter(|(_, p)| p.contiguous_pixels().is_some() || p.multiply_tint().is_some())
            .nth(511).is_some()
}

struct Batch {
    reclaim: Option<crate::resources::ParkNotice>,
    offer: Option<lift::Offer>,
    retry: bool,
    #[cfg(any(target_os = "linux", target_os = "android"))]
    owner_handoff: bool,
    parallel: bool,
    compact: bool,
    opening: Opening,
    return_partitions: bool,
    submitted: Instant,
    id: u64,
    ticket: std::sync::Weak<()>,
    redirect: Option<SyncSender<Packet>>,
    init: Option<Box<(Document, StrokeSpec,Option<HistoryInk>)>>,
    offset: usize,
    points: InputLog<InkPoint>,
    gaps: InputLog<usize>,
    end: bool,
    up: Option<InkPoint>,
}
struct Packet {
    refused: bool,
    work: Option<pacing::Work>,
    id: u64,
    ack: usize,
    pixels: Tiles,
    change: Change,
    sealed: Option<bool>,
    completed: Instant,
}
struct Lane {
    tx: SyncSender<Batch>,
    rx: Receiver<Packet>,
    redirect: Option<SyncSender<Packet>>,
}
impl Lane {
    // Do not let a failed prefix keep the private editor and the partly
    // rasterized plane alive while the UI still has a second batch queued.
    // The original samples, gaps and lift remain with the producer.
    fn refused(active: &mut Option<(u64, Editor)>, ack: usize, work: Option<pacing::Work>) -> Packet {
        let (id, editor) = active.take().unwrap();
        drop(editor);
        Packet { refused: true, work, id, ack, pixels: Tiles::default(),
                 change: Change::None, sealed: None, completed: Instant::now() }
    }

    /// An interrupted pen must not pin the active project, the second editor
    /// or an unconsumed tile packet while the window stays idle. Detach only
    /// the mailbox, keeping both workers for the next stroke.
    fn abandon(&mut self) {
        let (tx, rx) = sync_channel(2);
        self.rx = rx;
        self.redirect = Some(tx);
        // Wake an idle writer. A full inbox already holds expired batches.
        // Both cases cause the same reset before the next live contact.
        let _ = self.tx.try_send(Batch {
            reclaim: None,
            offer: None,
            retry: false,
            #[cfg(any(target_os = "linux", target_os = "android"))]
            owner_handoff: false,
            parallel: false,
            compact: false,
            opening: Opening::Off,
            return_partitions: false,
            submitted: Instant::now(),
            id: 0, ticket: std::sync::Weak::new(), redirect: None,
            init: None, offset: 0, points: InputLog::default(), gaps: InputLog::default(), end: false, up: None,
        });
    }

    fn spawn<const GROUP:bool, const TERMINAL:bool>(wake: crate::wake::Wake) -> Option<Self> {
        Self::run::<GROUP,TERMINAL>(wake, None)
    }

    fn run<const GROUP:bool, const TERMINAL:bool>(wake: crate::wake::Wake, _split: Option<bool>) -> Option<Self> {
        let (work, inbox) = sync_channel::<Batch>(2);
        let (mut out, ready) = sync_channel(2);
        std::thread::Builder::new()
            .name("ink-raster".into())
            .spawn(move || {
                struct NotifyOnExit(crate::wake::Wake);
                impl Drop for NotifyOnExit {
                    fn drop(&mut self) {
                        self.0.notify();
                    }
                }
                let _guard = NotifyOnExit(wake.clone());
                let mut active: Option<(u64, Editor)> = None;
                let mut split = crate::dry::Pair::default();
                #[cfg(test)]
                if let Some(force) = _split { split.switch(force); }
                #[cfg(all(test, feature = "heap-trace", target_os = "linux"))]
                let trace = std::env::var_os("MD_TEST_SHALLOW_TRACE").is_some();
                let mut split_id = 0;
                let mut moved = false;
                let mut dabs = Vec::new();
                'receive: while let Ok(mut batch) = inbox.recv() {
                    if batch.ticket.strong_count() == 0 {
                        active = None;
                        split.reset();
                        wake.notify();
                        continue;
                    }
                    if batch.init.is_some() { moved = false; }
                    let work = Some(lift::Offer::take(&mut batch, moved));
                    if let Some(next) = batch.redirect { out = next; }
                    if let Some(init) = batch.init {
                        let (doc, spec, history) = *init;
                        split.reset();
                        active = None;
                        if batch.parallel && history.is_none() && split.begin(&doc, &spec) {
                            split_id = batch.id;
                            if batch.compact {
                                let weights = batch.return_partitions && partition_weights(&doc, &spec);
                                split.pack_on_release(batch.return_partitions, weights);
                            }
                        } else {
                            let mut editor = Editor::new(doc);
                            editor.take_change();
                            if !begin(&mut editor,spec,history) {
                                break;
                            }
                            editor.publish_raster_only();
                            if batch.retry {
                                editor.recover_on_release();
                                #[cfg(any(target_os = "linux", target_os = "android"))]
                                if batch.owner_handoff { editor.use_owner_handoff(); }
                            } else if batch.compact && !batch.parallel {
                                editor.pack_large_on_release();
                                match batch.opening {
                                    Opening::Off => {}
                                    Opening::Shared => editor.enable_opening_replay(),
                                    Opening::Budgeted => editor.enable_budgeted_opening(),
                                }
                            }
                            else if batch.compact { editor.pack_on_release(); }
                            active = Some((batch.id, editor));
                        }
                    }
                    if split.active() {
                        if batch.id != split_id { continue; }
                        let count = batch.points.len();
                        let Some(joined) = split.render(crate::dry::Input {
                            samples: batch.points.into_shared(), start: 0,
                            count, offset: batch.offset, gaps: batch.gaps.into_owned(),
                            end: batch.end.then_some(batch.up), ticket: Some(batch.ticket.clone()),
                        }) else {
                            if batch.ticket.strong_count() == 0 {
                                wake.notify();
                                continue;
                            }
                            // A failed peer must never publish a half stroke.
                            // The producer owns every point for serial replay.
                            break;
                        };
                        let packet = Packet {
                            refused: joined.refused,
                            work,
                            id: batch.id, ack: batch.offset + count,
                            pixels: joined.image, change: joined.change, sealed: joined.sealed,
                            completed: Instant::now(),
                        };
                        if out.send(packet).is_err() && batch.ticket.strong_count() != 0 { return; }
                        wake.notify();
                        continue;
                    }
                    let Some((id, editor)) = &mut active else {
                        continue;
                    };
                    if *id != batch.id {
                        continue;
                    }
                    let ack = batch.offset + batch.points.len();
                    let mut sealed = None;
                    for run in crate::dry::runs(&batch.points,batch.offset,&batch.gaps) {
                        if batch.ticket.strong_count() == 0 {
                            active = None;
                            wake.notify();
                            continue 'receive;
                        }
                        if editor.stroke_refused() { break; }
                        if run.lift {editor.start_segment();}
                        let points=run.points;
                        dabs.clear();
                        if GROUP {
                            if TERMINAL && batch.end && run.last
                                && let Some(up) = batch.up
                            {
                                let done = if let Some(notice) = batch.reclaim.as_ref() {
                                    editor.try_end_batch_with_reclaim(points, up, &mut dabs, &|| {
                                        recovery::Wait::reclaim(notice, &batch.ticket, batch.id)
                                    })
                                } else {
                                    editor.try_end_batch_at(points, up, &mut dabs)
                                };
                                if let Some(changed) = done {
                                    sealed = Some(changed);
                                    break;
                                }
                            } else if editor.try_push_batch_into(points, &mut dabs) {
                                continue;
                            }
                        }
                        for &point in points {
                            dabs.clear();
                            editor.push_into(point, &mut dabs);
                            if editor.stroke_refused() { break; }
                        }
                    }
                    let sealed = sealed.or_else(|| {
                        (batch.end && !editor.stroke_refused()).then(|| commit(editor, batch.up))
                    });
                    #[cfg(all(test, feature = "heap-trace", target_os = "linux"))]
                    if trace {
                        mousedraw_ink::CoatBlock::trace_writer_packet();
                        let [blocks, capacity, bytes, shared, direct] = editor.live_blocks();
                        eprintln!("lean_step writer_packet id={id} offset={} through={ack} end={} retry={} refused={} dabs={} blocks={blocks} capacity={capacity} bytes={bytes} readers={shared} direct={direct} clock_us={}",
                            batch.offset, batch.end, batch.retry, editor.stroke_refused(), dabs.len(),
                            mousedraw_workset::Spool::writer_clock_us());
                        tests::memory::complex::trace_heap("packet");
                    }
                    // Return sole ownership of the sealed input before
                    // either kind of reply can race a recording or retry.
                    if batch.retry { drop((batch.points, batch.gaps)); }
                    let packet = if editor.stroke_refused() {
                        Self::refused(&mut active, ack, work)
                    } else {
                        let packet = Packet {
                            refused: false,
                            work,
                            id: *id,
                            ack,
                            change: editor.take_change(),
                            pixels: editor.doc().current_plane().clone(),
                            sealed,
                            completed: Instant::now(),
                        };
                        if batch.offset > 0 && !batch.end {
                            moved |= match &packet.change {
                                Change::None => false,
                                Change::Tiles(keys) => !keys.is_empty(),
                                Change::All => true,
                            };
                        }
                        if batch.end { active = None; }
                        packet
                    };
                    if out.send(packet).is_err() && batch.ticket.strong_count() != 0 {
                        return;
                    }
                    wake.notify();
                }
            })
            .ok()?;
        Some(Self {
            tx: work,
            rx: ready,
            redirect: None,
        })
    }
}
struct Trail {
    offer: Option<lift::Offer>,
    // Stays with the point log even when refusal replaces both editors
    // and the ticket. Only the front contact can have a reservation.
    #[cfg(any(target_os = "linux", target_os = "android"))]
    handoff: Option<mousedraw_canvas::history::HandoffWindow>,
    // The worker chooses its writer only when it accepts the init batch.
    // Subsequent pressure hints cannot turn a split contact into a serial one.
    initial_compact_serial: bool,
    // A wide layer can already consume both partition workspaces.
    // The first accepted batch alone determines physical ownership.
    single_coat: bool,
    initial_constrained: bool,
    retry: bool,
    id: u64,
    ticket: std::sync::Arc<()>,
    spec: StrokeSpec,
    history:Option<HistoryInk>,
    points: InputLog<InkPoint>,
    // Sorted indices of first points after a lifted return. The usual
    // unbroken stroke keeps an empty vector and allocates no side buffer.
    gaps: InputLog<usize>,
    ack: usize,
    sent: usize,
    in_flight: usize,
    released: Option<Instant>,
    /// Retain the real lift separately from moves until this stroke is
    /// committed. A disconnected worker can then replay the same boundary.
    up: Option<InkPoint>,
    seal_sent: bool,
    submitted: Option<Instant>,
    pacing: pacing::Pacing,
    display: DisplayInk,
    baseline: Option<Tiles>,
}
impl Trail {
    fn samples(&self) -> usize {
        self.points.len() + usize::from(self.up.is_some())
    }

    /// A real sample or a guide's intermediate point can be delivered
    /// after a synthetic hold with a newer clock. Keep its full payload
    /// at the same instant, without adding an artificial spray interval.
    #[inline]
    fn spray_time(&self,mut p:InkPoint)->InkPoint {
        if self.spec.brush.airbrush_hz>0. && let Some(last)=self.points.last() {
            p.time_us=p.time_us.max(last.time_us);
        }
        p
    }
}
/// A committed stroke for a user-started action recording. Shared texture
/// handles live only until the recording worker resolves their identifiers.
/// No layer snapshot is queued.
pub(crate) struct ActionInk {
    pub spec: StrokeSpec,
    pub points: Vec<InkPoint>,
    pub gaps:Vec<usize>,
    pub size: [u32;2],
    pub release: bool,
}
#[derive(Default)]
pub(crate) struct ActionResults {
    pub strokes: VecDeque<(u64,Box<ActionInk>)>,
    pub skipped: usize,
    pub last: Option<u64>,
    samples: usize,
}
pub struct Paint {
    #[cfg(test)]
    legacy_dispatch: bool,
    native_history: usize,
    // Actual 16-bit moves held by this callback. A native packet may
    // also contain a down, ignored records, or events consumed by tools.
    deferred_moves: u8,
    #[cfg(test)]
    pub(crate) overlap_frames: bool,
    #[cfg(feature="diagnostics")]
    pub(crate) diagnostics:diagnostics::Monitor,
    lane: Option<Lane>,
    pub(crate) pending_park: Option<crate::resources::ParkNotice>,
    recovery: Option<recovery::Wait>,
    trails: VecDeque<Trail>,
    // Only the first stroke can have acknowledged samples. Count the
    // retained input (including lifts) once, even during a worker restart.
    retained: usize,
    pub(crate) trim_after_shortage: bool,
    pub(crate) refused_contact: bool,
    // The notification survives until the next frame and can refer to a
    // different contact from the one the user just asked to undo.
    pub(crate) last_refused_id: u64,
    prefix_us: u64,
    urgent: bool,
    parallel: bool,
    compact: bool,
    shared_opening: bool,
    rgb_available_mib: Option<u32>,
    parallel_multiply: Option<mousedraw_canvas::tiles::TilesToken>,
    scarce_memory: bool,
    // Only the visible frame can arm this one-shot deadline. A stationary
    // pen without predicted dabs needs no extra frame.
    retract: Cell<Option<Instant>>,
    serial: u64,
    /// Count of confirmed or in-flight samples, excluding prediction.
    pub committed: u64,
    pub peak_backlog: usize,
    /// Recording is opt-in for the one project bound to this LAN session.
    pub sharing: bool,
    pub recorded: VecDeque<(u64, Document, mousedraw_coop::Replay)>,
    pub(crate) action_results: Option<ActionResults>,
}
impl Default for Paint {
    fn default() -> Self {
        Self::with_wake(Default::default())
    }
}
impl Paint {
    pub fn with_wake(wake: crate::wake::Wake) -> Self {
        Self::with_lane(Lane::spawn::<true,true>(wake))
    }
    #[cfg(test)]
    pub(crate) fn paired_worker(arm:usize) -> Self {
        let wake = Default::default();
        let lane = match arm {
            0 => Lane::run::<false,false>(wake, Some(false)),
            1 => Lane::run::<true,false>(wake, Some(false)),
            2 => Lane::run::<true,true>(wake, Some(false)),
            3 => Lane::run::<true,true>(wake, Some(true)),
            _ => unreachable!(),
        };
        assert!(lane.is_some());
        Self::with_lane(lane)
    }
    #[cfg(test)]
    pub(crate) fn worker_available(&self) -> bool { self.lane.is_some() }
    fn with_lane(lane:Option<Lane>) -> Self {
        Self {
            #[cfg(test)]
            legacy_dispatch: false,
            native_history: 0,
            deferred_moves: 0,
            #[cfg(feature="diagnostics")]
            diagnostics:Default::default(),
            #[cfg(test)]
            overlap_frames: true,
            lane,
            pending_park: None,
            recovery: None,
            trails: VecDeque::new(),
            retained: 0,
            trim_after_shortage: false,
            refused_contact: false,
            last_refused_id: 0,
            prefix_us: pacing::prefix_us(60.),
            urgent: false,
            parallel: true,
            compact: false,
            shared_opening: false,
            rgb_available_mib: None,
            parallel_multiply: None,
            scarce_memory: false,
            retract: Cell::new(None),
            serial: 0,
            committed: 0,
            peak_backlog: 0,
            sharing: false,
            recorded: VecDeque::new(),
            action_results: None,
        }
    }
}
impl Paint {
    pub(crate) fn set_refresh(&mut self, hz: f32) {
        self.prefix_us = pacing::prefix_us(hz);
    }

    // Snapshot this hint at contact start only. Avoid extra projection
    // work on a large device with ample memory or an unknown budget.
    pub(crate) fn opening_budget(&mut self, memory: Option<(u32, u32, bool)>) {
        self.rgb_available_mib = memory.and_then(|(free, total, _)| {
            ((513..=1024).contains(&total) && free <= total / 2).then_some(free)
        });
        self.shared_opening = memory.is_some_and(|(free, total, low)| {
            (1..=512).contains(&total) || low && (1..=256).contains(&free)
        });
    }

    // An OS budget can arrive between frames. It can limit the next RGB
    // prefix, but must not change the writer, lift window or retry policy.
    pub(crate) fn observe_opening_pressure(&mut self, free: u32, total: u32, low: bool) {
        self.scarce_memory = total > 0 && (free < 192 || low && free <= 256);
    }

    // A system trim can arrive after both partitions accepted the down.
    // Do not restart the writers or change their ownership. Keep the
    // usual small handoff available to the producer if a retry is needed.
    #[cfg(any(target_os = "linux", target_os = "android"))]
    pub(crate) fn protect_active_handoff(&mut self, editor: &Editor) {
        if let Some(t) = self.trails.front_mut()
            && self.compact && t.initial_constrained && !t.initial_compact_serial
            && t.sent != 0 && !t.retry && !t.seal_sent && t.spec.tool == Tool::Brush
            && t.handoff.is_none()
        {
            t.handoff = editor.reserve_raster_handoff();
        }
    }

    pub(crate) fn set_workload(&mut self, urgent: bool, single_worker: bool, compact: bool) {
        self.urgent = urgent;
        self.parallel = !single_worker;
        self.compact = compact;
    }

    pub fn start(&mut self, editor: &mut Editor, spec: StrokeSpec, point: InkPoint) -> bool {
        self.start_inner(editor,spec,point,None)
    }
    pub fn start_history(&mut self,editor:&mut Editor,spec:StrokeSpec,point:InkPoint,source:HistoryInk)->bool{
        if source.check(editor.doc()).is_err(){return false;}
        self.start_inner(editor,spec,point,Some(source))
    }
    fn start_inner(&mut self,editor:&mut Editor,mut spec:StrokeSpec,point:InkPoint,history:Option<HistoryInk>)->bool{
        // Freeze automatic compatibility once. The preview, raster thread,
        // restart log and remote peer must use identical sampling semantics.
        spec.brush = spec.brush.at_contact(spec.tool, editor.doc().depth == mousedraw_canvas::Depth::Sixteen);
        if self.trails.is_empty() {
            if !begin(editor,spec.clone(),history.clone()) {
                return false;
            }
        } else if self.trails.back().is_some_and(|t| t.released.is_none())
            || !editor.doc().edit_mask
                && editor.doc().active_layer().alpha_lock
                && spec.tool == Tool::Eraser
        {
            return false;
        }
        self.serial += 1;
        let display = if history.is_some(){DisplayInk::default()}else{DisplayInk::new(&spec,editor.doc(),point)};
        let baseline = self
            .trails
            .is_empty()
            .then(|| editor.doc().active_layer().pixels.clone());
        self.retained += 1;
        self.trails.push_back(Trail {
            offer: None,
            #[cfg(any(target_os = "linux", target_os = "android"))]
            handoff: None,
            initial_compact_serial: false,
            single_coat: false,
            initial_constrained: false,
            retry: false,
            id: self.serial,
            ticket: std::sync::Arc::new(()),
            display,
            baseline,
            spec,
            history,
            points: InputLog::Owned(vec![point]),
            gaps: InputLog::default(),
            ack: 0,
            sent: 0,
            in_flight: 0,
            released: None,
            up: None,
            seal_sent: false,
            submitted: None,
            pacing: Default::default(),
        });
        self.dispatch(editor);
        true
    }
    pub(crate) fn resume_segment(&mut self,editor:&mut Editor,point:InkPoint){
        let Some(t)=self.trails.back_mut().filter(|t|t.released.is_none())else{return;};
        t.gaps.push(t.points.len());
        t.display.opening=None;
        if let Some(sampler)=&mut t.display.sampler{sampler.start_segment();}
        self.point(editor,point);
    }
    /// Freehand prediction would extend beyond a lazy cursor, bridge a
    /// return or leave a curved guide. Continue to show every real sample.
    pub(crate) fn constrain_preview(&mut self){
        if let Some(t)=self.trails.back_mut(){
            t.display.expires=None;
            t.display.predict=false;
        }
    }
    pub(crate) fn spray_point(&self)->Option<InkPoint> {
        let t=self.trails.back()?;
        if t.released.is_some() || t.spec.brush.airbrush_hz<=0. {return None;}
        t.points.last().copied()
    }
    // A native history is already in memory. Defer only intermediate
    // motion dispatches inside that synchronous callback. Down, release,
    // cancellation, and lifecycle flushes keep their own paths.
    pub(crate) fn begin_native_history(&mut self, records: usize) -> bool {
        // A long suffix may itself take multiple frame intervals. Let its
        // first real prefix start immediately, even at a low refresh rate.
        self.deferred_moves = 0;
        self.native_history = if (6..=12).contains(&records) { records } else { 0 };
        self.native_history != 0
    }

    /// Use only when the same native buffer already contains the matching
    /// hardware up. No additional callback is needed to finish this stroke.
    pub(crate) fn begin_lift_history(&mut self, records: usize) -> bool {
        if (13..=48).contains(&records) {
            self.deferred_moves = 0;
            self.native_history = records;
            true
        } else {
            self.begin_native_history(records)
        }
    }

    pub fn point(&mut self, editor: &mut Editor, point: InkPoint) {
        let Some(t) = self.trails.back_mut() else {
            return;
        };
        if t.released.is_some() {
            return;
        }
        let point=t.spray_time(point);
        self.retained += 1;
        t.points.push(point);
        t.display.point(point);
        if self.native_history > 0 {
            self.native_history -= 1;
            if editor.doc().depth == mousedraw_canvas::Depth::Sixteen {
                self.deferred_moves = self.deferred_moves.saturating_add(1);
                return;
            }
        }
        if (self.shared_opening || t.single_coat) && self.compact && (!self.parallel || t.single_coat)
            && t.offer.is_some()
            && editor.doc().depth == mousedraw_canvas::Depth::Sixteen
        {
            lift::Offer::first_motion(t, editor.doc().dimensions());
        }
        // Wake the writer immediately for ink that must come from real pixels.
        // Further coalesced samples stay in the contiguous input log until a
        // channel slot is known to be free, even under GPU or disk pressure.
        let early = !t.display.preview || t.display.full_prefix || t.display.frozen
            || (t.spec.tool == Tool::Eraser && t.spec.brush.opacity < 1.);
        if (t.display.turn_ack>t.sent && t.in_flight<2) || (early && t.in_flight == 0)
            || t.points.len().saturating_sub(t.sent) >= if early { 4 } else { 16 }
        {
            self.dispatch(editor);
        }
    }
    pub(crate) fn date_sample(&mut self, time_us: u64, sampled: Instant) {
        if let Some(t) = self.trails.back_mut()
            && let Some(expires) = &mut t.display.expires
            && t.points.last().is_some_and(|p| p.time_us == time_us)
            && let Some(deadline) = sampled.checked_add(PREDICTION_LIFETIME)
        {
            // Receipt can only shorten the default window. Invalid/future
            // hardware timestamps can never prolong it.
            *expires = (*expires).min(deadline);
        }
    }
    pub(crate) fn next_frame(&self, now: Instant, next: Option<Duration>) -> Option<Duration> {
        match self.retract.take() {
            Some(at) => {
                let delay = at.saturating_duration_since(now);
                Some(next.map_or(delay, |other| other.min(delay)))
            }
            None => next,
        }
    }
    fn append_prediction(&self, line: &DisplayInk, now: Instant, hz: f32, out: &mut Vec<Dab>) {
        if let Some(until) = line.predict_until(now, hz, out) {
            // The newest open trail is the sole possible predictor.
            self.retract.set(Some(until));
        }
    }
    pub fn release(&mut self, editor: &mut Editor, time: Instant) {
        self.seal(editor, None, time);
    }
    pub fn release_at(&mut self, editor: &mut Editor, raw: InkPoint, time: Instant) {
        self.seal(editor, Some(raw), time);
    }
    fn seal(&mut self, editor: &mut Editor, up: Option<InkPoint>, time: Instant) {
        if let Some(t) = self.trails.back_mut()
            && t.released.is_none()
        {
            t.released = Some(time);
            let up=up.map(|p|t.spray_time(p));
            self.retained += usize::from(up.is_some());
            t.up = up;
            t.display.seal(up);
            if let Some(raw) = up {
                let single = self.compact && (!self.parallel || t.single_coat);
                lift::Offer::seal(t, raw, single);
            }
        }
        self.check_recovery(editor);
        self.dispatch(editor);
    }
    pub fn cancel(&mut self, editor: &mut Editor) {
        if let Some(cancelled) = self.trails.pop_back_if(|t| t.released.is_none()) {
            #[cfg(feature="diagnostics")]
            self.diagnostics.cancel(cancelled.id);
            self.retained -= cancelled.samples();
            let sent = cancelled.sent > 0;
            drop(cancelled); // expire the worker's ticket before replacing its mailbox
            self.retract.set(None);
            if self.trails.is_empty() {
                self.recovery = None;
                if sent && let Some(lane) = &mut self.lane { lane.abandon(); }
                editor.cancel();
            }
        }
    }
    pub fn busy(&self) -> bool {
        !self.trails.is_empty()
    }
    // This concerns the *previous* committed step, never a speculative
    // copy of the live raster. Require the front contact's actual writer,
    // not the current scheduling hint or a second, still queued contact.
    pub(crate) fn wide_compact_writer(&self, editor: &Editor, total: u32) -> bool {
        let Some(t) = self.trails.front() else { return false; };
        if self.lane.is_none() || t.sent == 0 || t.retry || t.history.is_some()
            || t.spec.tool != Tool::Brush || t.spec.brush.size < 4096.
            || editor.doc().depth != mousedraw_canvas::Depth::Sixteen || editor.doc().edit_mask
        {
            return false;
        }
        (1..=512).contains(&total) && t.initial_compact_serial && t.initial_constrained
            || (1..=1024).contains(&total) && self.compact
                && editor.doc().active_layer().pixels.len() >= 768 && compact_coat(editor.doc(), &t.spec)
    }

    // The storage worker may borrow the before-image only after a real
    // release. Never start a speculative write in front of a queued pen.
    pub(crate) fn large_ending(&self, editor: &Editor, wide: bool) -> bool {
        self.lane.is_some() && self.trails.len() == 1 && !self.sharing
            && self.trails.front().is_some_and(|t| {
                t.seal_sent && t.in_flight == 1 && t.ack > 0 && t.sent == t.points.len()
                    && t.released.is_some() && t.up.is_some() && !t.retry
                    && (if wide {
                        self.compact && editor.doc().active_layer().pixels.len() >= 768
                            && compact_coat(editor.doc(), &t.spec)
                    } else { t.initial_compact_serial && t.initial_constrained })
                    && t.spec.tool == Tool::Brush && t.spec.brush.size >= 4096.
                    && t.history.is_none() && t.gaps.is_empty()
                    && !t.offer.as_ref().is_some_and(lift::Offer::prefix_only)
            })
            && editor.doc().depth == mousedraw_canvas::Depth::Sixteen && !editor.doc().edit_mask
    }
    pub(crate) fn pending_contact_id(&self) -> Option<u64> {
        self.trails.back().map(|t| t.id)
    }
    pub(crate) fn queued_contact(&self) -> bool {
        self.lane.is_some() && self.trails.len() > 1
    }
    pub fn backlog(&self) -> usize {
        self.retained - self.trails.front().map_or(0, |t| t.ack)
    }
    fn disconnect(&mut self) {
        #[cfg(feature="diagnostics")]
        self.diagnostics.restart();
        self.recovery = None;
        self.lane = None;
        if let Some(t) = self.trails.front_mut() {
            #[cfg(any(target_os = "linux", target_os = "android"))]
            { t.handoff = None; }
            if t.ack > 0 && (t.display.full_prefix || t.display.frozen || t.display.turn_ack!=0) {
                // Old confirmed pixels remain on screen until poll replays
                // the point log. Their old prefix cannot be painted again.
                t.display = DisplayInk::default();
            }
            t.offer = None;
            t.initial_compact_serial = false;
            t.single_coat = false;
            t.initial_constrained = false;
            t.ack = 0;
            t.sent = 0;
            t.in_flight = 0;
            t.seal_sent = false;
        }
    }
    fn dispatch(&mut self, editor: &Editor) {
        self.dispatch_inner(editor, false);
    }
    fn dispatch_inner(&mut self, editor: &Editor, flush: bool) {
        self.peak_backlog = self.peak_backlog.max(self.backlog());
        let Some(lane) = &mut self.lane else {
            return;
        };
        let Some(t) = self.trails.front_mut() else {
            return;
        };
        if (t.retry && t.released.is_none()) || t.in_flight >= 2 || t.seal_sent || (t.sent == t.points.len() && t.released.is_none()) {
            return;
        }
        if t.retry && let Some(wait) = &mut self.recovery {
            if !flush {
                wait.start(editor);
                return;
            }
            wait.report("flush", editor);
            self.recovery = None;
        }
        // Split only when BOTH slots can take the complete suffix now.
        // A single free slot, a pending lift or a lifecycle flush must not
        // wait for another vsync to hand the writer the rest of the ink.
        let bounded = !flush && t.in_flight == 0 && t.released.is_none();
        #[cfg(test)]
        let bounded = bounded && !self.legacy_dispatch;
        let pending = t.points.len() - t.sent;
        let count = if bounded {
            let budget = if self.urgent { self.prefix_us.min(3000) } else { self.prefix_us };
            t.pacing.chunk(pending, budget, editor.doc().depth == mousedraw_canvas::Depth::Sixteen)
        } else { pending };
        let through = t.sent + count;
        let more = through < t.points.len();
        let end = !more && t.released.is_some();
        let init = (t.sent == 0).then(|| Box::new((editor.raster_source(),t.spec.clone(),t.history.clone())));
        let gaps = t.gaps.partition_point(|&i| i < t.sent)..t.gaps.partition_point(|&i| i < through);
        // At <=1 GiB the second RGB stroke over an already wide layer
        // can need another full 16-bit plane while the owner of the old
        // one is still displaying it. At down only, consider the single
        // writer once its potential raw footprint reaches 96 MiB. Do not
        // change unrelated contacts or the global worker policy.
        let limited_rgb = self.rgb_available_mib.is_some() && self.compact && !end && !t.retry
            && init.as_deref().is_some_and(|(doc, spec, history)| {
                history.is_none() && spec.brush.paint_mode == Default::default()
                    && doc.active_layer().pixels.len() >= 768 && compact_coat(doc, spec)
            });
        let constrained = (self.shared_opening || limited_rgb || t.single_coat)
            && editor.doc().depth == mousedraw_canvas::Depth::Sixteen;
        // A single writer can project a stationary RGB prefix or carry
        // a constant-color Multiply as weights over the previous plane.
        let single_coat = t.single_coat || limited_rgb || constrained && self.parallel && self.compact && !t.retry && !end
            && init.as_deref().is_some_and(|(doc, spec, history)| {
                history.is_none() && compact_coat(doc, spec)
                    && (spec.brush.paint_mode == Default::default()
                        || self.scarce_memory
                        || !self.parallel_multiply.as_ref().is_some_and(|token| token.matches(doc.current_plane())))
            });
        let parallel = self.parallel && !single_coat;
        let compact_serial = self.compact && !parallel && !t.retry;
        let offer = lift::Offer::queued(t, compact_serial, end, constrained);
        let opening = if compact_serial && !end && let Some((doc, spec, history)) = init.as_deref() {
            // At 16 bits, four full pages cost half a MiB. If the
            // potential working plane alone needs half the free estimate,
            // also budget its opening before a second writer-sized copy.
            // Keep the same writer, sampling order and terminal policy.
            let pages = doc.active_layer().pixels.len();
            let wide_base = self.shared_opening && pages >= 768
                || limited_rgb && self.rgb_available_mib.is_some_and(|mib| pages >= mib as usize * 4);
            if (self.scarce_memory || wide_base) && history.is_none() && budgeted_rgb(doc, spec) {
                Opening::Budgeted
            } else if self.shared_opening || limited_rgb
                // A Standard press also keeps full precision until release.
                // Only share the initial display of an already single writer.
                // Do not change batching, ownership or the retry window.
                || self.rgb_available_mib.is_some() && pages >= 768 && history.is_none()
                    && doc.depth == mousedraw_canvas::Depth::Eight && spec.brush.paper_enabled()
                    && unmasked_wide_rgb(doc, spec)
            {
                Opening::Shared
            } else {
                Opening::Off
            }
        } else {
            Opening::Off
        };
        let replay = t.retry && end && t.sent == 0;
        let batch = Batch {
            // An offered motion packet uses this only if a real lift
            // arrives before rasterization. Never delay a live preview.
            reclaim: if (end || offer.is_some()) && t.sent > 0 {
                recovery::Wait::candidate(t, editor, self.pending_park.as_ref())
            } else { None },
            offer: offer.clone(),
            // Read only with init. A thermal event must never split or
            // recombine the tile ownership of an ongoing contact.
            retry: t.retry,
            #[cfg(any(target_os = "linux", target_os = "android"))]
            owner_handoff: t.retry && t.handoff.is_some(),
            parallel: parallel && !t.retry,
            compact: self.compact || t.retry,
            opening,
            // At 2048 px the first two writers can recycle enough heap
            // for the next contact. Returning both partitions at that
            // size instead forces new mappings into a tight RGB prefix.
            return_partitions: constrained && parallel && self.compact && !t.retry
                && init.is_some() && t.spec.brush.size >= 4096.,
            id: t.id,
            ticket: std::sync::Arc::downgrade(&t.ticket),
            redirect: lane.redirect.take(),
            init,
            points: t.points.packet(t.sent..through, replay),
            gaps: t.gaps.packet(gaps, replay),
            offset: t.sent,
            end,
            up: if end { t.up } else { None },
            submitted: Instant::now(),
        };
        let submitted = batch.submitted;
        #[cfg(any(target_os = "linux", target_os = "android"))]
        if batch.init.is_some() && !t.retry {
            // A full mailbox can defer the very first submission. Reuse
            // its window only if the eventual writer is still constrained.
            if compact_serial && constrained && t.spec.tool == Tool::Brush {
                if t.handoff.is_none() { t.handoff = editor.reserve_raster_handoff(); }
            } else {
                t.handoff = None;
            }
        }
        // During a lifecycle flush only, cancelled batches can occupy
        // every slot without a reply to wait on. Their mailbox has been
        // dropped by abandon(). Never wait with a live reply outstanding.
        let sent = if flush && t.in_flight == 0 {
            lane.tx.send(batch).map_err(|err| TrySendError::Disconnected(err.0))
        } else {
            lane.tx.try_send(batch)
        };
        match sent {
            Ok(()) => {
                if t.sent == 0 {
                    t.initial_compact_serial = compact_serial;
                    t.single_coat = single_coat;
                    t.initial_constrained = constrained;
                }
                t.offer = offer;
                t.in_flight += 1;
                t.sent = through;
                t.seal_sent = end;
                t.submitted = Some(submitted);
                // Only a split suffix can take this second slot. Never wait
                // for the next display frame to feed an otherwise idle writer.
                if more && t.in_flight == 1 {
                    self.dispatch_inner(editor, false);
                }
            }
            Err(TrySendError::Full(batch)) => lane.redirect = batch.redirect,
            Err(TrySendError::Disconnected(_)) => self.disconnect(),
        }
    }
    // The application holds the exact point log (including resumed
    // segments and the hardware up) until a confirmed commit. When memory
    // runs out, revoke old replies and try once after lift. A single
    // terminal batch can omit the live masks and shared display copies.
    fn allocation_refused(&mut self, editor: &mut Editor) {
        let Some(t) = self.trails.front_mut() else { return; };
        #[cfg(any(target_os = "linux", target_os = "android"))]
        if t.retry { t.handoff = None; }
        self.trim_after_shortage = true;
        editor.cancel();
        t.ticket = std::sync::Arc::new(());
        if let Some(lane) = &mut self.lane { lane.abandon(); }
        self.retract.set(None);
        #[cfg(test)]
        if std::env::var_os("MD_TEST_RECOVERY_COUNTS").is_some() {
            if t.retry { eprintln!("contact_replay_refused"); }
            else { eprintln!("contact_replay_start"); }
            if std::env::var_os("MD_TEST_SHALLOW_TRACE").is_some() {
                #[cfg(feature = "heap-trace")]
                let clock = mousedraw_workset::Spool::writer_clock_us();
                #[cfg(not(feature = "heap-trace"))]
                let clock = 0;
                eprintln!("lean_step replay id={} retry={} ack={} sent={} seal={} waiting={} park={} used={} clock_us={clock}",
                    t.id, t.retry, t.ack, t.sent, t.seal_sent, t.in_flight,
                    editor.parked().count(), editor.history_bytes());
            }
        }
        if !t.retry {
            self.recovery = recovery::Wait::eligible(t, editor, self.pending_park.as_ref());
            t.retry = true;
            t.offer = None;
            t.initial_compact_serial = false;
            t.single_coat = false;
            t.initial_constrained = false;
            t.display = DisplayInk::default();
            t.ack = 0;
            t.sent = 0;
            t.seal_sent = false;
            t.in_flight = 0;
            t.submitted = None;
            #[cfg(feature="diagnostics")]
            self.diagnostics.restart();
            if begin(editor, t.spec.clone(), t.history.clone()) {
                return;
            }
        }
        self.refused_contact = true;
        self.last_refused_id = t.id;
        #[cfg(feature="diagnostics")]
        self.diagnostics.cancel(t.id);
        self.complete(editor, false);
        if let Some(next) = self.trails.front_mut() {
            next.baseline = Some(editor.doc().active_layer().pixels.clone());
            let ok = begin(editor, next.spec.clone(), next.history.clone());
            debug_assert!(ok);
        }
    }

    fn try_park(&mut self, editor: &mut Editor) -> bool {
        if let Some(notice) = &mut self.pending_park {
            if notice.poll(editor) { return true; }
            self.pending_park = None;
        }
        false
    }

    fn acknowledge(&mut self, editor: &mut Editor, timing: &mut Timing, p: Packet) {
        let after_commit = p.sealed.is_some()
            && self.pending_park.as_ref().is_some_and(|notice| notice.preparing(editor));
        if !after_commit { self.try_park(editor); }
        let Some(t) = self.trails.front_mut() else {
            return;
        };
        if t.id != p.id || p.ack < t.ack {
            return;
        }
        if p.refused {
            drop(p);
            self.allocation_refused(editor);
            return;
        }
        // Return the address space before committing history or preparing
        // the next contact. Stale packets and provisional prefixes cannot
        // release the active contact's window.
        #[cfg(any(target_os = "linux", target_os = "android"))]
        if p.sealed.is_some() { t.handoff = None; }
        if let Some(work) = p.work {
            if p.sealed.is_none() && t.ack != 0 && work.started >= work.submitted {
                t.pacing.observe(p.ack - t.ack, p.completed.saturating_duration_since(work.started));
            }
            #[cfg(feature="diagnostics")]
            self.diagnostics.work(p.id, work, p.completed, t.ack..p.ack, p.sealed.is_some());
        }
        t.ack = p.ack;
        t.in_flight = t.in_flight.saturating_sub(1);
        if t.in_flight == 0 && t.seal_sent && p.sealed.is_none() {
            // The writer preserved a first moving prefix instead of
            // joining a long lift. No later packet can be in flight.
            // Resume from the actual receipt, including an up-only tail.
            debug_assert!(t.released.is_some() && p.ack <= t.sent);
            t.sent = p.ack;
            t.seal_sent = false;
            t.offer = None;
        }
        t.display.trim(p.ack);
        #[cfg(feature="diagnostics")]
        let dirty=match &p.change{Change::None=>false,Change::Tiles(keys)=>!keys.is_empty(),Change::All=>true};
        editor.raster_update(p.pixels, p.change, p.sealed);
        #[cfg(feature="diagnostics")]
        self.diagnostics.ack(p.id,p.ack,editor.revision(),p.sealed,dirty,p.completed);
        if p.sealed.is_some() {
            if let Some(up) = t.released {
                timing
                    .commit
                    .record(p.completed.saturating_duration_since(up));
            }
            self.committed += 1;
            self.complete(editor, p.sealed == Some(true));
            if let Some(next) = self.trails.front_mut() {
                next.baseline = Some(editor.doc().active_layer().pixels.clone());
                let ok = begin(editor,next.spec.clone(),next.history.clone());
                debug_assert!(ok);
            }
            // Release the display baseline and let a queued contact share
            // its directory before retiring the old pixels, before dispatch.
            if after_commit { self.try_park(editor); }
        }
    }
    fn complete(&mut self, editor: &Editor, changed: bool) {
        let Some(mut trail) = self.trails.pop_front() else {
            return;
        };
        self.recovery = None;
        self.retained -= trail.samples();
        let replayable=trail.history.is_none()&&trail.gaps.is_empty();
        // A fixed Multiply over a successful parallel Multiply can stay
        // partitioned. Never use a numeric revision across tabs or pin
        // the last plane. A COW edit, replay or different type of stroke
        // immediately disqualifies the hint.
        self.parallel_multiply = (changed && replayable && !trail.retry
            && trail.initial_constrained && !trail.initial_compact_serial
            && trail.spec.brush.paint_mode != Default::default()
            && compact_coat(editor.doc(), &trail.spec))
            .then(|| editor.doc().current_plane().token());
        if changed && let Some(queue) = &mut self.action_results {
            use mousedraw_actions::{MAX_SAMPLES,MAX_STEPS};
            queue.last = Some(editor.revision());
            let count = trail.samples();
            if trail.history.is_some() || count > MAX_SAMPLES || queue.samples + count > MAX_SAMPLES * 2
                || queue.strokes.len() >= MAX_STEPS
            {
                queue.skipped += 1;
            } else {
                let mut points = if self.sharing&&replayable {
                    trail.points.to_vec()
                } else {
                    std::mem::take(&mut trail.points).into_owned()
                };
                points.extend(trail.up);
                let spec = StrokeSpec {
                    brush: trail.spec.brush.clone(),
                    tool: trail.spec.tool,
                    color: trail.spec.color,
                    seed: trail.spec.seed,
                };
                queue.samples += count;
                queue.strokes.push_back((editor.revision(),Box::new(ActionInk{
                    spec,points,gaps:std::mem::take(&mut trail.gaps).into_owned(),
                    size:editor.doc().dimensions(),release:trail.up.is_some(),
                })));
            }
        }
        // A history brush reads a private, session-only source. Peers get
        // the resulting tile delta, never the source or a regular pen replay.
        // MDC6 has no pen-lift markers inside a stroke. A tile delta retains
        // the exact gaps for peers running that protocol.
        if self.sharing && changed && replayable {
            self.record_lan(editor, trail.spec, trail.points.into_owned(), trail.up, Editor::try_snapshot);
        }
    }
    // Only the optional replay can be skipped. LAN compares committed
    // revisions and sends the full delta across any recording gap.
    pub(crate) fn record_lan(&mut self, editor: &Editor, spec: StrokeSpec,
        points: Vec<InkPoint>, up: Option<InkPoint>,
        snapshot: fn(&Editor) -> Option<(u64, Document)>)
    {
        if self.recorded.try_reserve(1).is_ok()
            && let Some((revision, doc)) = snapshot(editor)
        {
            let replay = mousedraw_coop::Replay {
                layer: doc.active,
                mask: doc.edit_mask,
                spec,
                points,
                up,
            };
            self.recorded.push_back((revision, doc, replay));
        }
    }
    /// Dispatch the tail of a native packet while the display is still
    /// waiting. Do not copy an active tile for every coalesced sub-sample.
    /// A burst of packets faster than 1 kHz stays in the input log until
    /// the next opportunity. The ordinary frame path has no time gate.
    pub(crate) fn packet_complete(&mut self,editor:&mut Editor,timing:&mut Timing,now:Instant){
        self.native_history = 0;
        let deferred = std::mem::take(&mut self.deferred_moves);
        if self.lane.is_none(){return;}
        let Some(t)=self.trails.front() else{return;};
        // Between native packets an already queued contact can start as
        // soon as its predecessor has landed. Keep the final seal for the
        // frame boundary so the desk never becomes idle between frames.
        if t.seal_sent && self.trails.len()==1{return;}
        if t.points.len()==t.sent && t.released.is_none(){return;}
        // Six or seven moves can already be one coalesced native packet.
        // Once the last reply has landed, no worker wake remains to send
        // it while the surface is held. Keep the ordinary gate for single
        // events and for a writer still processing its previous prefix.
        let pending = t.points.len() - t.sent;
        let idle_history = t.in_flight == 0 && deferred >= 6 && pending >= 6;
        if t.released.is_none() && pending < 8 && !idle_history && t.submitted.is_some_and(|at|
            now.saturating_duration_since(at)<Duration::from_millis(1)){return;}
        if t.in_flight!=0{self.take_ready(editor,timing);}
        if self.lane.is_some(){self.dispatch(editor);}
    }

    /// Start pending pigment work before a swap-chain wait, then take a
    /// second look immediately before resolving the canvas. Both calls
    /// are strictly non-blocking. In particular a worker failure must not
    /// move a complete replay into layout or target acquisition.
    pub(crate) fn before_acquire(&mut self, editor:&mut Editor, timing:&mut Timing){
        #[cfg(test)]
        if !self.overlap_frames{return;}
        if self.lane.is_none()||self.trails.is_empty(){return;}
        self.take_ready(editor,timing);
        if self.lane.is_some(){self.dispatch(editor);}
    }

    pub(crate) fn before_canvas(&mut self, editor:&mut Editor, timing:&mut Timing){
        #[cfg(test)]
        if !self.overlap_frames{return;}
        // Until a seal is sent, every possible answer is a movement prefix.
        // Refill a freed slot with the unsent suffix even if the stylus has
        // stopped moving. Drain replies before sending a waiting hardware up
        // so only a frame boundary can adopt the terminal result.
        let Some(t) = self.trails.front() else { return; };
        let Some(lane) = &self.lane else { return; };
        if t.in_flight == 0 { return; }
        if t.seal_sent && !t.offer.as_ref().is_some_and(lift::Offer::prefix_only) {
            // At most two batches, one FIFO reply per batch. Even when
            // both are ready only the first may be adopted in layout.
            // A refused prefix redirects the mailbox, so stop after it.
            if t.in_flight > 1 {
                match lane.rx.try_recv() {
                    Ok(p) => {
                        debug_assert!(p.sealed.is_none());
                        self.acknowledge(editor, timing, p);
                    }
                    Err(TryRecvError::Disconnected) => self.disconnect(),
                    Err(TryRecvError::Empty) => {}
                }
            }
            return;
        }
        self.take_ready(editor,timing);
        if self.lane.is_some() && self.trails.front().is_some_and(|t| {
            t.in_flight < 2 && !t.seal_sent && (t.sent < t.points.len() || t.released.is_some())
        }) {
            self.dispatch(editor);
        }
    }

    fn take_ready(&mut self, editor: &mut Editor, timing: &mut Timing) {
        while let Some(lane) = &self.lane {
            match lane.rx.try_recv() {
                Ok(p) => self.acknowledge(editor, timing, p),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.disconnect();
                    break;
                }
            }
        }
    }
    pub fn poll(&mut self, editor: &mut Editor, timing: &mut Timing) {
        self.take_ready(editor,timing);
        self.check_recovery(editor);
        if self.lane.is_none() {
            // A thread creation failure must not make the canvas read-only.
            while let Some(t) = self.trails.front_mut() {
                if t.retry && t.released.is_none() { break; }
                if t.sent == 0 {
                    editor.cancel();
                    begin(editor,t.spec.clone(),t.history.clone());
                    if t.retry { editor.pack_on_release(); }
                }
                let mut gap=t.gaps.partition_point(|&i|i<t.sent);
                for (i,&point) in t.points[t.sent..].iter().enumerate() {
                    if t.gaps.get(gap)==Some(&(t.sent+i)){
                        gap+=1;
                        editor.start_segment();
                    }
                    editor.push(point);
                }
                if editor.stroke_refused() {
                    self.allocation_refused(editor);
                    continue;
                }
                t.sent = t.points.len();
                t.ack = t.sent;
                t.display.trim(t.ack);
                if let Some(up) = t.released {
                    if let Some(notice) = &mut self.pending_park
                        && !notice.poll(editor)
                    {
                        self.pending_park = None;
                    }
                    let changed = commit(editor, t.up);
                    if editor.stroke_refused() {
                        self.allocation_refused(editor);
                        continue;
                    }
                    #[cfg(feature="diagnostics")]
                    if self.diagnostics.active(){
                        self.diagnostics.ack(t.id,t.ack,editor.revision(),Some(changed),changed,Instant::now());
                    }
                    timing.commit.record(up.elapsed());
                    self.committed += 1;
                    self.complete(editor, changed);
                    if let Some(next) = self.trails.front_mut() {
                        next.baseline = Some(editor.doc().active_layer().pixels.clone());
                        begin(editor,next.spec.clone(),next.history.clone());
                    }
                } else {
                    break;
                }
            }
        }
        self.dispatch(editor);
    }
    // A synchronous save/close cannot present intermediate replies. Drop
    // only the UI's hold on a wide, released prefix while waiting for its
    // final plane. Keep the worker's copy, ordered acknowledgements, dirty
    // set, contact log, before-image and any external snapshots. A normal
    // pen-up, a rendered frame and the single-thread fallback never do this.
    fn release_flush_prefix(&self, editor: &mut Editor) {
        if self.lane.is_none() || editor.doc().edit_mask { return; }
        let Some(t) = self.trails.front() else { return; };
        if t.ack == 0 || t.released.is_none() || !t.initial_compact_serial || t.retry
            || t.spec.brush.size < 1024. || t.in_flight == 0
        {
            return;
        }
        if let Some(base) = &t.baseline
            && !base.same(editor.doc().current_plane())
        {
            editor.raster_update(base.clone(), Change::None, None);
        }
    }

    /// A flush is used only for deterministic tests, explicit lifecycle boundaries
    /// or actions requiring a complete document. Never called on normal pen-up.
    pub fn finish_all(&mut self, editor: &mut Editor, timing: &mut Timing) {
        self.release(editor, Instant::now());
        while self.busy() {
            self.release_flush_prefix(editor);
            self.poll(editor, timing);
            self.release_flush_prefix(editor);
            let waiting = self.try_park(editor);
            if self.busy()
                && let Some(lane) = &self.lane
            {
                // A full queue can still be draining cancelled input. No
                // response is possible until the live packet is submitted.
                if self.trails.front().is_some_and(|t| t.in_flight == 0) {
                    self.dispatch_inner(editor, true);
                    continue;
                }
                if waiting {
                    match lane.rx.recv_timeout(Duration::from_millis(8)) {
                        Ok(p) => self.acknowledge(editor, timing, p),
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                        Err(_) => self.disconnect(),
                    }
                } else {
                    match lane.rx.recv() {
                        Ok(p) => self.acknowledge(editor, timing, p),
                        Err(_) => self.disconnect(),
                    }
                }
            }
        }
    }
    pub fn paint(
        &self,
        painter: &egui::Painter,
        view: &View,
        doc: &Document,
        prediction: bool,
        hz: f32,
        lut: Option<&mousedraw_composite_gpu::Lut>,
    ) {
        let layer = doc.active_layer();
        if doc.edit_mask || doc.selection.is_some() || layer.parent.is_some() {
            return;
        }
        if layer.mask.is_some()
            || mousedraw_canvas::vector_mask::for_layer(doc,layer).is_some()
            || layer.clip
            || layer.blend != mousedraw_canvas::Blend::Normal
            || doc
                .layers
                .iter()
                .rev()
                .find(|l| l.visible)
                .is_none_or(|l| l.id != doc.active)
        {
            return;
        }
        for trail in &self.trails {
            if !trail.display.ready(trail.ack) {
                continue;
            }
            let brush = &trail.spec.brush;
            let wet = trail.spec.tool != Tool::Brush
                || brush.ink_mode() != mousedraw_ink::PaintMode::default()
                || layer.alpha_lock
                || brush.color_pickup > 0.
                || brush.wetness > 0.
                || brush.dilution > 0.;
            let line = &trail.display;
            // A color transform and wet mixing do not commute. Show the
            // exact worker tiles for those brushes when proofing.
            if lut.is_some() && (wet || !brush.continuous(trail.spec.tool)){continue;}
            let mut predicted = Vec::new();
            if prediction && line.predict {
                self.append_prediction(line, Instant::now(), hz, &mut predicted);
            }
            let ack = line.confirmed(trail.ack);
            let (complete, pending) = line.dabs.split_at(ack);
            if predicted.is_empty() && pending.is_empty() {
                continue;
            }
            #[cfg(feature="diagnostics")]
            let _capture=self.diagnostics.preview(trail.id,line,pending.len(),predicted.len());
            let corners = view.corners(egui::Pos2::ZERO, view.size.to_pos2());
            // Reconstruct the small affected rectangle on the document
            // grid before projecting it. Subsequent queued dry strokes do
            // not own a substrate yet, and proofed colours need the LUT.
            if wet || (lut.is_none() && trail.baseline.is_some()) {
                let Some(baseline) = trail.baseline.as_ref() else {
                    continue;
                };
                let visible = line.history(complete);
                mousedraw_preview::paint_liquid_with_baseline(
                    painter,
                    &trail.spec,
                    doc,
                    corners,
                    visible,
                    pending,
                    &predicted,
                    baseline,
                );
            } else if brush.continuous(trail.spec.tool) {
                let mut rgba = rgba8(crate::display::in_proof(trail.spec.color,lut));
                rgba[3] = (rgba[3] as f32
                    * brush.opacity
                    * (layer.opacity as f32 / 65535.)
                    * (layer.fill_opacity as f32 / 65535.))
                    .round() as u8;
                let tail=&line.dabs[ack.saturating_sub(1)..];
                let mut points=Vec::with_capacity(tail.len()+predicted.len());
                for d in tail.iter().chain(&predicted){
                    if d.break_before&&!points.is_empty(){points.push(mousedraw_preview::Point::BREAK);}
                    let at=view.screen(egui::pos2(d.x,d.y));
                    points.push(mousedraw_preview::Point{
                        x:at.x,y:at.y,radius:d.radius*view.zoom,
                        opacity:(d.opacity/brush.opacity.max(0.00001)).clamp(0.,1.),
                    });
                }
                let draw = if ack > 0 {
                    mousedraw_preview::paint_tail
                } else {
                    mousedraw_preview::paint_clipped
                };
                draw(painter, &points, rgba, brush.hardness, corners);
            } else {
                let visible = line.history(complete);
                mousedraw_preview::paint_dabs(
                    painter,
                    &trail.spec,
                    doc,
                    corners,
                    visible,
                    pending,
                    &predicted,
                );
            }
        }
    }
}

#[cfg(test)]
pub(crate) use tests::memory::layered_fixture;

#[cfg(test)]
mod tests {
    mod queued;
    mod early;
    mod lift;
    mod lift_safety;
    #[cfg(any(target_os = "linux", target_os = "android"))]
    mod handoff;
    #[cfg(target_os = "linux")]
    mod refusal;
    pub(super) mod memory;
    use super::*;
    use mousedraw_canvas::Depth;
    use mousedraw_ink::Brush;
    mod fence;
    mod segments;
    mod overlap;
    mod suffix;
    mod pacing;

    #[test]
    fn low_free_memory_changes_new_writers_and_decodes_without_rewriting_limits() {
        use crate::{Event, desk::Desk};
        use mousedraw_workset::Priority;
        for mobile in [true, false] {
            let mut desk = Desk::new(Default::default(), mobile, None);
            let limits = desk.resources.limits.clone();
            for (free, compact) in [(4096, false), (192, false), (191, true), (96, true),
                                    (0, true), (192, false), (4096, false)] {
                desk.event(Event::MemoryBudget {
                    total_mib: 8192, available_mib: free, low: false,
                });
                desk.poll_resources();
                assert!(!desk.low_memory());
                assert_eq!(desk.paint.compact, compact);
                assert_eq!(desk.paint.parallel, !compact);
                assert_eq!(desk.resources.limits, limits);
                let job = desk.resources.queue().unwrap()
                    .submit(Priority::Interactive, 1, |ctx| Ok(ctx.prefer_compact_tiles())).unwrap();
                assert_eq!(job.join().unwrap(), compact);
            }
        }
    }

    #[test]
    fn extra_opening_work_requires_a_specific_constrained_budget() {
        let mut worker = Paint::default();
        for (input, expected) in [
            (None, false), (Some((0, 0, true)), false),
            (Some((225, 512, false)), true), (Some((333, 1024, false)), false),
            (Some((256, 4096, true)), true), (Some((257, 4096, true)), false),
            (Some((124, 4096, false)), false), (Some((3200, 8192, false)), false),
        ] {
            worker.opening_budget(input);
            assert_eq!(worker.shared_opening, expected);
        }
    }

    #[test]
    fn active_pigment_uses_authoritative_frames_instead_of_a_normal_colour_prediction() {
        let doc = Document::new(128, 32, Depth::Sixteen).unwrap();
        let p = InkPoint::new(25.,18.,0.6,13000);
        let brush=Brush { hardness:1.,..Default::default() };
        let mut s=StrokeSpec { brush, tool:Tool::Brush,color:[65535;4],seed:13 };
        assert!(DisplayInk::new(&s,&doc,p).preview);
        s.brush.controls.pigment=Some(mousedraw_ink::Pigment {
            mode:mousedraw_canvas::Blend::Multiply,strength:0.41,..Default::default()
        });
        let ink=DisplayInk::new(&s,&doc,p);
        assert!(!ink.preview && !ink.predict && ink.sampler.is_none());
        s.brush.controls.pigment.as_mut().unwrap().strength=0.;
        assert!(DisplayInk::new(&s,&doc,p).preview);
    }

    #[test]
    fn a_scattered_pickup_is_never_shown_as_individual_drags() {
        let doc = Document::new(128, 32, Depth::Sixteen).unwrap();
        let p = InkPoint::new(25., 18., 0.6, 13000);
        let brush = Brush::studio_default(Tool::Smudge);
        let mut spec = StrokeSpec { brush, tool: Tool::Smudge, color: [65535; 4], seed: 21 };
        assert!(DisplayInk::new(&spec, &doc, p).preview);
        spec.brush.count = 6;
        spec.brush.scatter = 0.35;
        let mut line = DisplayInk::new(&spec, &doc, p);
        line.point(InkPoint { x: 65., time_us: 18000, ..p });
        assert!(!line.preview && !line.predict && line.sampler.is_none());
        assert!(line.dabs.is_empty() && line.expires.is_none());
    }

    #[test]
    fn deposition_requires_the_true_layer_even_when_the_pen_is_opaque() {
        let doc = Document::new(128, 32, Depth::Sixteen).unwrap();
        let p = InkPoint::new(25., 18., 0.6, 13000);
        for tool in [Tool::Brush, Tool::Eraser] {
            let mut brush = Brush::studio_default(tool);
            brush.controls.deposition = Some(mousedraw_ink::Deposition { adhesion: 0.41, glaze: 1. });
            let spec = StrokeSpec { brush, tool, color: [65535; 4], seed: 21 };
            let line = DisplayInk::new(&spec, &doc, p);
            assert!(!line.preview && !line.predict && line.sampler.is_none());
        }
    }

    #[test]
    fn independent_masks_do_not_receive_an_unmasked_prediction_or_eraser() {
        use mousedraw_ink::DualTip;
        let doc = Document::new(128, 32, Depth::Sixteen).unwrap();
        let p = InkPoint::new(25., 18., 0.6, 13000);
        for tool in [Tool::Brush, Tool::Eraser, Tool::Smudge] {
            let brush = Brush { dual: Some(DualTip {
                independent: Some(Default::default()), ..DualTip::default()
            }), ..Brush::studio_default(tool) };
            let spec = StrokeSpec { brush, tool, color: [65535; 4], seed: 21 };
            let mut ink = DisplayInk::new(&spec, &doc, p);
            ink.point(InkPoint { x: 68., time_us: 17000, ..p });
            assert!(!ink.preview && !ink.predict && ink.sampler.is_none());
            assert!(ink.dabs.is_empty() && ink.expires.is_none());
        }
    }

    #[test]
    fn forecast_retracts_once_even_if_the_pen_and_worker_are_idle() {
        let doc = Document::new(128, 32, Depth::Sixteen).unwrap();
        let mut editor = Editor::new(doc.clone());
        let mut direct = Editor::new(doc);
        let mut paint = Paint::default();
        let spec = StrokeSpec {
            brush: Brush {
                size: 12.,
                stabilization: 0.,
                ..Brush::studio_default(Tool::Brush)
            },
            tool: Tool::Brush,
            color: [4000, 15000, 37000, 65535],
            seed: 19,
        };
        let down = InkPoint::new(8., 16., 0.7, 2_000);
        let moved = InkPoint::new(37., 16., 0.9, 10_000);
        let up = InkPoint::new(37., 22., 0.3, 90_000);
        assert!(direct.begin(spec.clone()));
        direct.push(down);
        direct.push(moved);
        assert!(direct.end_at(up));
        let t = Instant::now();
        let ms = Duration::from_millis;
        assert!(paint.start(&mut editor, spec, down));
        let mut out = Vec::new();
        paint.append_prediction(&paint.trails[0].display, t, 120., &mut out);
        assert!(out.is_empty());
        assert_eq!(paint.next_frame(t, None), None);

        paint.point(&mut editor, moved);
        paint.date_sample(moved.time_us, t);
        let line = &paint.trails[0].display;
        assert_eq!(line.expires, Some(t + ms(16)));
        let n = line.dabs.len();
        for hz in [60., 120., 240.] {
            for (next, present_ms, expected) in [
                (None, 5, ms(11)),
                (Some(ms(2)), 7, ms(2)),
                (Some(ms(200)), 13, ms(3)),
                (None, 24, Duration::ZERO),
            ] {
                out.clear();
                paint.append_prediction(line, t + ms(4), hz, &mut out);
                assert!(!out.is_empty());
                let presented = t + ms(present_ms);
                assert_eq!(paint.next_frame(presented, next), Some(expected));
                assert_eq!(paint.next_frame(presented, None), None);
            }
            // A late packet, or the scheduled expiry frame itself, cannot
            // create another estimate just because the sampler still exists.
            for elapsed in [16, 100, 5000] {
                out.clear();
                paint.append_prediction(line, t + ms(elapsed), hz, &mut out);
                assert!(out.is_empty());
                assert_eq!(paint.next_frame(t + ms(elapsed), None), None);
            }
        }
        assert_eq!(line.dabs.len(), n);
        assert_eq!(paint.trails[0].points, [down, moved]);
        paint.release_at(&mut editor, up, Instant::now());
        paint.append_prediction(&paint.trails[0].display, t, 120., &mut out);
        assert!(out.is_empty());
        paint.finish_all(&mut editor, &mut Timing::default());
        for y in 0..32 {
            assert_eq!(
                editor.doc().current_plane().row(0, y, 128),
                direct.doc().current_plane().row(0, y, 128),
            );
        }
    }

    #[test]
    fn restored_pixels_survive_restart_and_are_never_sent_as_a_pen_replay(){
        let mut editor=Editor::new(Document::new(175,36,Depth::Sixteen).unwrap());
        let mut source=Tiles::default();
        source.row_mut(127,13,175)[0]=[60123,411,17,65535];
        let src=HistoryInk::plain(source,[175,36]);
        let mut paint=Paint::default();
        let mut clock=Timing::default();
        paint.sharing=true;
        let brush=Brush{pressure_size:false,size:18.,opacity:1.,hardness:1.,flow:1.,..Brush::default()};
        let spec=StrokeSpec{tool:Tool::Brush,brush,color:[0;4],seed:7};
        assert!(paint.start_history(&mut editor,spec,InkPoint::new(127.5,13.5,1.,0),src));
        assert!(!paint.trails[0].display.preview);
        paint.disconnect();
        paint.finish_all(&mut editor,&mut clock);
        assert_eq!(editor.doc().current_plane().pixel(127,13),[60123,411,17,65535]);
        assert!(paint.recorded.is_empty());
        assert_eq!(editor.history().next_back(),Some("历史记录画笔"));
        assert!(editor.undo());
        assert_eq!(editor.doc().current_plane().pixel(127,13),[0;4]);
    }

    #[test]
    fn queued_and_restarted_contacts_preserve_the_real_lift_exactly_once() {
        for mode in 0..3 {
            let doc = Document::new(160, 96, Depth::Sixteen).unwrap();
            let mut direct = Editor::new(doc.clone());
            let mut editor = Editor::new(doc);
            let mut paint = Paint::default();
            let mut clock = Timing::default();
            if mode == 1 {
                paint.disconnect();
            }
            for index in 0..2 {
                let spec = StrokeSpec {
                    brush: Brush {
                        size: 18.,
                        hardness: 1.,
                        minimum_size: 0.07,
                        stabilization: 0.83,
                        pressure_smoothing: 0.58,
                        ..Brush::default()
                    },
                    color: [93, 147, 39001, 65535],
                    tool: Tool::Brush,
                    seed: index,
                };
                let y = 21.5 + index as f32 * 35.;
                let down = InkPoint::new(9.5, y, 0.96, 0);
                let motion = InkPoint::new(46.5, y + 8., 0.89, 8000);
                let lift = InkPoint::new(135.5, y, 0.14, 16000);
                assert!(direct.begin(spec.clone()));
                direct.push(down);
                direct.push(motion);
                assert!(direct.end_at(lift));
                assert!(paint.start(&mut editor, spec, down));
                paint.point(&mut editor, motion);
                paint.release_at(&mut editor, lift, Instant::now());
                // A second boundary from focus loss cannot replace the lift.
                paint.release(&mut editor, Instant::now());
                let trail = paint.trails.back().unwrap();
                assert_eq!(trail.points.len(), 2);
                assert_eq!(trail.up, Some(lift));
                assert_eq!(trail.display.dabs.len(), 3);
                assert_eq!(trail.display.dabs.last().unwrap().x, lift.x);
            }
            if mode == 2 {
                paint.disconnect();
            }
            paint.finish_all(&mut editor, &mut clock);
            assert_eq!(paint.committed, 2);
            assert_eq!(clock.commit.count(), 2);
            assert_eq!(paint.backlog(), 0);
            assert_eq!(editor.history().count(), 2);
            for y in 0..96 {
                for x in 0..160 {
                    assert_eq!(
                        editor.doc().current_plane().pixel(x, y),
                        direct.doc().current_plane().pixel(x, y),
                        "worker mode {mode} at ({x},{y})"
                    );
                }
            }
        }
    }
}
