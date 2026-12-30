//! Trial strokes have their own small canvas and their own input history.
//! Keep one packet in flight. All later hardware points remain in the
//! ordered UI log. Once lifted, a contact is immutable and the worker
//! can drain the unprocessed tail without waiting for each UI frame.
use super::*;

pub(super) struct Pending {
    pub(super) trace: Trace,
    pub(super) released: bool,
    pub(super) replay: bool,
    spec: StrokeSpec,
    sent: usize,
    ticket: Arc<()>,
}

impl Pending {
    pub(super) fn new(trace: Trace, trial: Trial, brush: Brush, replay: bool) -> Self {
        let spec = trial.spec(brush, trace.tool, trace.seed, trace.pixels);
        Self { trace, spec, sent: 0, ticket: Arc::new(()), released: replay, replay }
    }
}

enum Command {
    Reset,
    Draw(Box<Packet>),
}
struct Packet {
    ticket: Weak<()>,
    initial: Option<(Document, StrokeSpec)>,
    samples: Arc<Vec<InkPoint>>,
    start: usize,
    finish: bool,
    replay: bool,
    wake: Option<crate::wake::Wake>,
}
struct Reply {
    ticket: Weak<()>,
    finish: bool,
    frame: Option<(Document, Change)>,
}

pub(super) struct Worker {
    tx: SyncSender<Command>,
    rx: Receiver<Reply>,
    pub(super) in_flight: bool,
}

#[derive(Default)]
struct Target {
    editor: Option<Editor>,
    split: crate::dry::Pair,
    sheet: Option<Document>,
    output: Vec<mousedraw_ink::Dab>,
}

impl Target {
    fn paint(&mut self, packet: &mut Packet) -> Option<(Document, Change)> {
        let ticket = &packet.ticket;
        let current = || ticket.strong_count() != 0;
        if !current() { return None; }
        if let Some((base, spec)) = packet.initial.take() {
            self.clear();
            if self.split.begin(&base, &spec) {
                self.sheet = Some(base);
            } else {
                let mut editor = Editor::new(base);
                editor.set_history_limit(0, 1);
                editor.take_change();
                if !editor.begin(spec) { return None; }
                self.editor = Some(editor);
            }
        }
        if self.split.active() {
            let count = packet.samples.len().checked_sub(packet.start + usize::from(packet.finish))?;
            let frame = self.split.render(crate::dry::Input {
                samples: packet.samples.clone(),
                start: packet.start,
                count,
                offset: 0,
                gaps: Vec::new(),
                end: packet.finish.then(|| packet.samples.last().copied()),
                ticket: Some(ticket.clone()),
            })?;
            if frame.sealed.is_some() != packet.finish || !current() { return None; }
            let mut document = self.sheet.as_ref()?.clone();
            document.active_mut().pixels = frame.image;
            let change = if packet.replay { Change::All } else { frame.change };
            return Some((document, change));
        }
        let editor = self.editor.as_mut()?;
        self.output.clear();
        let points = packet.samples.get(packet.start..)?;
        if packet.finish {
            let (&up, moves) = points.split_last()?;
            finish_if_current(editor, moves, up, &mut self.output, &current);
        } else if !editor.try_push_batch_into(points, &mut self.output) {
            for &p in points {
                if !current() { return None; }
                self.output.clear();
                editor.push_into(p, &mut self.output);
            }
        }
        if !current() { return None; }
        // A replay can remove pixels outside the footprint of the new
        // brush. Publish it only after the actual lift and replace all.
        let change = if packet.replay { Change::All } else { editor.take_change() };
        Some((editor.doc().clone(), change))
    }

    fn clear(&mut self) {
        self.sheet = None;
        self.editor = None;
        self.split.reset();
    }

    fn apply(&mut self, mut packet: Box<Packet>) -> Reply {
        let frame = self.paint(&mut packet);
        if frame.is_none() || packet.finish { self.clear(); }
        Reply { ticket: packet.ticket, finish: packet.finish, frame }
    }
}

impl Worker {
    fn start() -> Option<Self> {
        Self::launch(None)
    }
    fn launch(_split: Option<bool>) -> Option<Self> {
        let (tx, request) = mpsc::sync_channel(2);
        let (output, rx) = mpsc::sync_channel(1);
        std::thread::Builder::new().name("brush-tryout".into()).spawn(move || {
            let mut target = Target::default();
            #[cfg(test)]
            if let Some(on) = _split { target.split.switch(on); }
            while let Ok(command) = request.recv() {
                match command {
                    Command::Reset => target.clear(),
                    Command::Draw(mut packet) => {
                        let wake = packet.wake.take();
                        let reply = target.apply(packet);
                        if output.send(reply).is_err() { break; }
                        if let Some(wake) = wake { wake.notify(); }
                    }
                }
            }
        }).ok()?;
        Some(Self { tx, rx, in_flight: false })
    }

    pub(super) fn reset(&self) {
        // A full channel can only contain another reset behind the single
        // outstanding packet. The ticket still invalidates every stale reply.
        let _ = self.tx.try_send(Command::Reset);
    }
}

impl Sheet {
    pub(super) fn check_replay(&mut self, trial: Trial, brush: &Brush) {
        let Some(p) = self.queue.front().filter(|p| p.replay) else { return; };
        let t = &p.trace;
        let requested = trial.spec(brush.clone(), t.tool, t.seed, t.pixels);
        if requested.color != p.spec.color || requested.brush != p.spec.brush {
            self.cancel();
        }
    }

    pub(super) fn needs_poll(&self) -> bool {
        self.lane.as_ref().is_some_and(|w| w.in_flight) ||
            self.queue.front().is_some_and(|p| p.sent < p.trace.samples.len())
    }

    fn accept(&mut self, reply: Reply) {
        if let Some(w) = &mut self.lane { w.in_flight = false; }
        let Some(front) = self.queue.front() else { return; };
        if !reply.ticket.ptr_eq(&Arc::downgrade(&front.ticket)) { return; }
        let Some((document, change)) = reply.frame else {
            self.unavailable();
            return;
        };
        self.editor = Editor::new(document);
        self.change.merge(change);
        if reply.finish {
            let p = self.queue.pop_front().unwrap();
            self.record(Some(p.trace), p.replay);
        }
    }

    fn unavailable(&mut self) {
        // No input is discarded when an OS thread or channel is unavailable.
        // Retrying starts from the last committed document and the same seed.
        self.failed = true;
        self.lane = None;
        if let Some(p) = self.queue.front_mut() {
            p.sent = 0;
            p.ticket = Arc::new(());
        }
        self.restore();
    }

    pub(super) fn retry(&mut self) {
        self.failed = false;
        self.pump();
    }

    pub(super) fn pump(&mut self) {
        if self.failed { return; }
        if let Some(w) = &self.lane && w.in_flight {
            match w.rx.try_recv() {
                Ok(reply) => self.accept(reply),
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => self.unavailable(),
            }
            if self.failed { return; }
        }
        let Some(pending) = self.queue.front_mut() else { return; };
        let path = &pending.trace.samples;
        if pending.sent == path.len() { return; }
        if self.lane.is_none() { self.lane = Worker::start(); }
        let Some(lane) = &mut self.lane else {
            self.unavailable();
            return;
        };
        // Never send a suffix until its predecessor was acknowledged.
        // The whole immutable tail travels by reference once the user
        // lifts. Live contacts copy only a short slice so the UI retains
        // unique ownership of the mutable log and never copies its prefix.
        let finish = pending.released;
        let (samples, start, stop) = if finish {
            (path.clone(), pending.sent, path.len())
        } else {
            let stop = path.len().min(pending.sent + 16);
            (Arc::new(path[pending.sent..stop].to_vec()), 0, stop)
        };
        let initial = (pending.sent == 0).then(|| {
            let base = self.cursor - usize::from(pending.replay);
            (self.history[base].document.clone(), pending.spec.clone())
        });
        let packet = Packet {
            ticket: Arc::downgrade(&pending.ticket),
            initial, samples, start, finish, replay: pending.replay, wake: self.wake.clone(),
        };
        match lane.tx.try_send(Command::Draw(Box::new(packet))) {
            Ok(()) => {
                pending.sent = stop;
                lane.in_flight = true;
            }
            Err(mpsc::TrySendError::Full(_)) => {}
            Err(mpsc::TrySendError::Disconnected(_)) => self.unavailable(),
        }
    }

    #[cfg(test)]
    pub(super) fn settle(&mut self) {
        while self.needs_poll() {
            self.pump();
            assert!(!self.failed, "scratch worker failed");
            if let Some(lane) = &self.lane && lane.in_flight {
                let reply = lane.rx.recv_timeout(Duration::from_secs(15)).unwrap();
                self.accept(reply);
            }
        }
        assert!(!self.failed);
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
