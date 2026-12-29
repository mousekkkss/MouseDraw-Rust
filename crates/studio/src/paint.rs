//! Input never waits for a raster job or for a GPU readback.
//! One writer owns the high-precision brush. All raw samples remain available
//! until acknowledgement, so a lost worker can restart from its input.
use mousedraw_canvas::{Change, Document, Editor, InkPoint, StrokeSpec, Tiles, Tool, rgba8};
use mousedraw_ink::{Dab, PreviewSampler};
use std::{
    collections::VecDeque,
    sync::mpsc::{Receiver, SyncSender, TryRecvError, TrySendError, sync_channel},
    time::Instant,
};
struct DisplayInk {
    preview: bool,
    predict: bool,
    sampler: Option<PreviewSampler>,
    dabs: Vec<Dab>,
    ends: Vec<usize>,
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
        // A partially covered dab belongs to exactly one document projection.
        // Never redraw a second tip over its actual, partially transparent cap.
        let preview = (spec.tool != Tool::Brush || opaque)
            && brush.symmetry == mousedraw_ink::Symmetry::None
            && !doc.edit_mask
            && doc.selection.is_none()
            && layer.parent.is_none()
            && layer.mask.is_none()
            && mousedraw_canvas::vector_mask::for_layer(doc,layer).is_none()
            && !layer.clip
            && layer.blend == mousedraw_canvas::Blend::Normal
            && doc
                .layers
                .iter()
                .rev()
                .find(|l| l.visible)
                .is_some_and(|l| l.id == doc.active);
        let predict =
            preview && opaque && !layer.alpha_lock && brush.paint_mode == Default::default();
        let sampler = preview.then(|| {
            PreviewSampler::new(
                brush.clone(),
                spec.tool,
                spec.color,
                spec.seed,
                doc.dimensions(),
            )
        });
        let mut line = Self {
            preview,
            predict,
            sampler,
            dabs: Vec::new(),
            ends: Vec::new(),
            discarded: 0,
        };
        line.point(point);
        line
    }
    fn point(&mut self, p: InkPoint) {
        if !self.preview {
            return;
        }
        if let Some(sampler) = &mut self.sampler {
            sampler.push_into(p, &mut self.dabs);
        }
        self.ends.push(self.discarded + self.dabs.len());
    }
    fn confirmed(&self, ack: usize) -> usize {
        if !self.preview || ack == 0 {
            return 0;
        }
        self.ends[ack - 1]
            .saturating_sub(self.discarded)
            .min(self.dabs.len())
    }
    fn trim(&mut self, ack: usize) {
        let n = self.confirmed(ack);
        if n > 1536 {
            let drop = n - 128;
            self.dabs.drain(..drop);
            self.discarded += drop;
        }
    }
    fn seal(&mut self, up: Option<InkPoint>) {
        if let Some(sampler) = self.sampler.take() {
            if let Some(raw) = up {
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

struct Batch {
    id: u64,
    init: Option<Box<(Document, StrokeSpec)>>,
    offset: usize,
    points: Vec<InkPoint>,
    end: bool,
    up: Option<InkPoint>,
}
struct Packet {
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
}
impl Lane {
    fn spawn(wake: crate::wake::Wake) -> Option<Self> {
        let (work, inbox) = sync_channel::<Batch>(2);
        let (out, ready) = sync_channel(2);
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
                let mut dabs = Vec::new();
                while let Ok(batch) = inbox.recv() {
                    if let Some(init) = batch.init {
                        let (doc, spec) = *init;
                        let mut editor = Editor::new(doc);
                        editor.take_change();
                        if !editor.begin(spec) {
                            break;
                        }
                        active = Some((batch.id, editor));
                    }
                    let Some((id, editor)) = &mut active else {
                        continue;
                    };
                    if *id != batch.id {
                        continue;
                    }
                    let ack = batch.offset + batch.points.len();
                    for point in batch.points {
                        dabs.clear();
                        editor.push_into(point, &mut dabs);
                    }
                    let sealed = batch.end.then(|| commit(editor, batch.up));
                    let packet = Packet {
                        id: *id,
                        ack,
                        change: editor.take_change(),
                        pixels: editor.doc().current_plane().clone(),
                        sealed,
                        completed: Instant::now(),
                    };
                    if batch.end {
                        active = None;
                    }
                    if out.send(packet).is_err() {
                        return;
                    }
                    wake.notify();
                }
            })
            .ok()?;
        Some(Self {
            tx: work,
            rx: ready,
        })
    }
}
struct Trail {
    id: u64,
    spec: StrokeSpec,
    points: Vec<InkPoint>,
    ack: usize,
    sent: usize,
    in_flight: usize,
    released: Option<Instant>,
    /// Retain the real lift separately from moves until this stroke is
    /// committed. A disconnected worker can then replay the same boundary.
    up: Option<InkPoint>,
    seal_sent: bool,
    display: DisplayInk,
    baseline: Option<Tiles>,
}
pub struct Paint {
    lane: Option<Lane>,
    trails: VecDeque<Trail>,
    serial: u64,
    /// Count of confirmed or in-flight samples, excluding prediction.
    pub committed: u64,
    pub peak_backlog: usize,
    /// Recording is opt-in for the one project bound to this LAN session.
    pub sharing: bool,
    pub recorded: VecDeque<(u64, Document, mousedraw_coop::Replay)>,
}
impl Default for Paint {
    fn default() -> Self {
        Self::with_wake(Default::default())
    }
}
impl Paint {
    pub fn with_wake(wake: crate::wake::Wake) -> Self {
        Self {
            lane: Lane::spawn(wake),
            trails: VecDeque::new(),
            serial: 0,
            committed: 0,
            peak_backlog: 0,
            sharing: false,
            recorded: VecDeque::new(),
        }
    }
}
impl Paint {
    pub fn start(&mut self, editor: &mut Editor, spec: StrokeSpec, point: InkPoint) -> bool {
        if self.trails.is_empty() {
            if !editor.begin(spec.clone()) {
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
        let display = DisplayInk::new(&spec, editor.doc(), point);
        let baseline = self
            .trails
            .is_empty()
            .then(|| editor.doc().active_layer().pixels.clone());
        self.trails.push_back(Trail {
            id: self.serial,
            display,
            baseline,
            spec,
            points: vec![point],
            ack: 0,
            sent: 0,
            in_flight: 0,
            released: None,
            up: None,
            seal_sent: false,
        });
        self.dispatch(editor);
        true
    }
    pub fn point(&mut self, editor: &mut Editor, point: InkPoint) {
        let Some(t) = self.trails.back_mut() else {
            return;
        };
        if t.released.is_some() {
            return;
        }
        t.points.push(point);
        t.display.point(point);
        // Wake the writer immediately for ink that must come from real pixels.
        // Further coalesced samples stay in the contiguous input log until a
        // channel slot is known to be free, even under GPU or disk pressure.
        if (!t.display.preview && t.in_flight == 0)
            || t.points.len().saturating_sub(t.sent) >= if t.display.preview { 16 } else { 4 }
        {
            self.dispatch(editor);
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
            t.up = up;
            t.display.seal(up);
        }
        self.dispatch(editor);
    }
    pub fn cancel(&mut self, editor: &mut Editor) {
        if self.trails.back().is_some_and(|t| t.released.is_none()) {
            self.trails.pop_back();
            if self.trails.is_empty() {
                editor.cancel();
            }
        }
    }
    pub fn busy(&self) -> bool {
        !self.trails.is_empty()
    }
    pub fn backlog(&self) -> usize {
        self.trails
            .iter()
            .map(|t| t.points.len() - t.ack + usize::from(t.up.is_some()))
            .sum()
    }
    fn disconnect(&mut self) {
        self.lane = None;
        if let Some(t) = self.trails.front_mut() {
            t.ack = 0;
            t.sent = 0;
            t.in_flight = 0;
            t.seal_sent = false;
        }
    }
    fn dispatch(&mut self, editor: &Editor) {
        self.peak_backlog = self.peak_backlog.max(self.backlog());
        let Some(lane) = &self.lane else {
            return;
        };
        let Some(t) = self.trails.front_mut() else {
            return;
        };
        if t.in_flight >= 2 || t.seal_sent || (t.sent == t.points.len() && t.released.is_none()) {
            return;
        }
        let end = t.released.is_some();
        let init = (t.sent == 0).then(|| Box::new((editor.snapshot().1, t.spec.clone())));
        let batch = Batch {
            id: t.id,
            init,
            points: t.points[t.sent..].to_vec(),
            offset: t.sent,
            end,
            up: t.up,
        };
        match lane.tx.try_send(batch) {
            Ok(()) => {
                t.in_flight += 1;
                t.sent = t.points.len();
                t.seal_sent = end;
            }
            Err(TrySendError::Full(_)) => {} // durable input still held by the producer
            Err(TrySendError::Disconnected(_)) => self.disconnect(),
        }
    }
    fn acknowledge(&mut self, editor: &mut Editor, timing: &mut Timing, p: Packet) {
        let Some(t) = self.trails.front_mut() else {
            return;
        };
        if t.id != p.id || p.ack < t.ack {
            return;
        }
        t.ack = p.ack;
        t.in_flight = t.in_flight.saturating_sub(1);
        t.display.trim(p.ack);
        editor.raster_update(p.pixels, p.change, p.sealed);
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
                let ok = editor.begin(next.spec.clone());
                debug_assert!(ok);
            }
        }
    }
    fn complete(&mut self, editor: &Editor, changed: bool) {
        let Some(trail) = self.trails.pop_front() else {
            return;
        };
        if self.sharing && changed {
            let (revision, doc) = editor.snapshot();
            let replay = mousedraw_coop::Replay {
                layer: doc.active,
                mask: doc.edit_mask,
                spec: trail.spec,
                points: trail.points,
                up: trail.up,
            };
            self.recorded.push_back((revision, doc, replay));
        }
    }
    pub fn poll(&mut self, editor: &mut Editor, timing: &mut Timing) {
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
        if self.lane.is_none() {
            // A thread creation failure must not make the canvas read-only.
            while let Some(t) = self.trails.front_mut() {
                if t.sent == 0 {
                    editor.cancel();
                    editor.begin(t.spec.clone());
                }
                for &point in &t.points[t.sent..] {
                    editor.push(point);
                }
                t.sent = t.points.len();
                t.ack = t.sent;
                t.display.trim(t.ack);
                if let Some(up) = t.released {
                    let changed = commit(editor, t.up);
                    timing.commit.record(up.elapsed());
                    self.committed += 1;
                    self.complete(editor, changed);
                    if let Some(next) = self.trails.front_mut() {
                        next.baseline = Some(editor.doc().active_layer().pixels.clone());
                        editor.begin(next.spec.clone());
                    }
                } else {
                    break;
                }
            }
        }
        self.dispatch(editor);
    }
    /// A flush is used only for deterministic tests, explicit lifecycle boundaries
    /// or actions requiring a complete document. Never called on normal pen-up.
    pub fn finish_all(&mut self, editor: &mut Editor, timing: &mut Timing) {
        self.release(editor, Instant::now());
        while self.busy() {
            self.poll(editor, timing);
            if self.busy()
                && let Some(lane) = &self.lane
            {
                match lane.rx.recv() {
                    Ok(p) => self.acknowledge(editor, timing, p),
                    Err(_) => self.disconnect(),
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
            if !trail.display.preview {
                continue;
            }
            let brush = &trail.spec.brush;
            let wet = trail.spec.tool != Tool::Brush
                || brush.paint_mode != mousedraw_ink::PaintMode::default()
                || layer.alpha_lock
                || brush.color_pickup > 0.
                || brush.wetness > 0.
                || brush.dilution > 0.;
            let line = &trail.display;
            // A color transform and wet mixing do not commute. Show the
            // exact worker tiles for those brushes when proofing.
            if lut.is_some() && (wet || !brush.continuous(trail.spec.tool)){continue;}
            let mut predicted = Vec::new();
            if prediction
                && line.predict
                && let Some(sampler) = &line.sampler
            {
                sampler.predict_into((500_000. / hz.clamp(30., 240.)) as u64, &mut predicted);
            }
            let ack = line.confirmed(trail.ack);
            let (complete, pending) = line.dabs.split_at(ack);
            if predicted.is_empty() && pending.is_empty() {
                continue;
            }
            let corners = view.corners(egui::Pos2::ZERO, view.size.to_pos2());
            if wet {
                let Some(baseline) = trail.baseline.as_ref() else {
                    continue;
                };
                let visible = &complete[complete.len().saturating_sub(128)..];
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
                let points: Vec<_> = line.dabs[ack.saturating_sub(1)..]
                    .iter()
                    .chain(&predicted)
                    .map(|d| {
                        let at = view.screen(egui::pos2(d.x, d.y));
                        mousedraw_preview::Point {
                            x: at.x,
                            y: at.y,
                            radius: d.radius * view.zoom,
                            opacity: (d.opacity / brush.opacity.max(0.00001)).clamp(0., 1.),
                        }
                    })
                    .collect();
                let draw = if ack > 0 {
                    mousedraw_preview::paint_tail
                } else {
                    mousedraw_preview::paint_clipped
                };
                draw(painter, &points, rgba, brush.hardness, corners);
            } else {
                let visible = &complete[complete.len().saturating_sub(128)..];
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
mod tests {
    use super::*;
    use mousedraw_canvas::Depth;
    use mousedraw_ink::Brush;
    mod fence;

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
