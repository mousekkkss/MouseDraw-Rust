use super::{
    compute::{Aid, Input, Runtime},
    packet::*,
    *,
};
use mousedraw_wire::{Endpoint, Event};
use std::task::{Context, Poll, Wake, Waker};
mod changes;
mod connection;
#[cfg(feature="diagnostics")]
mod diagnostics;

const STATUS_PERIOD: Duration = Duration::from_millis(90);

struct NetworkWake(SyncSender<Cmd>);

impl Wake for NetworkWake {
    fn wake(self: Arc<Self>) {
        // A full command queue means the consumer is already runnable.
        // Data stays in the transport's bounded FIFO, never in the marker.
        let _ = self.0.try_send(Cmd::NetworkReady);
    }
}

pub(super) fn network_waker(sender: SyncSender<Cmd>) -> Waker {
    Arc::new(NetworkWake(sender)).into()
}

pub(super) struct Channel {
    pub network: Waker,
    pub wake: crate::wake::Wake,
    pub rx: Receiver<Cmd>,
    pub send: SyncSender<Reply>,
    pub inbox: Inbox,
    pub stop: Arc<AtomicBool>,
}
enum State {
    Host(Box<Authority>),
    Guest(Box<Replica>),
}
impl State {
    fn host(&self) -> bool {
        matches!(self, Self::Host(_))
    }
    fn doc(&self) -> Option<&Document> {
        match self {
            Self::Host(h) => Some(h.doc()),
            Self::Guest(r) => r.doc(),
        }
    }
    fn shared_doc(&self) -> Option<Arc<Document>> {
        match self {
            Self::Host(h) => Some(h.shared_doc()),
            Self::Guest(r) => r.shared_doc(),
        }
    }
    fn stats(&self) -> Stats {
        match self {
            Self::Host(h) => h.stats(),
            Self::Guest(r) => r.stats(),
        }
    }
    fn conflict(&self) -> Option<&str> {
        match self {
            Self::Host(h) => h.conflict(),
            Self::Guest(r) => r.conflict(),
        }
    }
    fn mark(&mut self, before: &Arc<Document>, doc: Arc<Document>, replay: Option<Replay>) -> Result<()> {
        match self {
            Self::Host(h) => h.mark_shared(before, doc, replay),
            Self::Guest(r) => r.mark_shared(before, doc, replay),
        }
    }
}
struct Worker {
    #[cfg(feature="diagnostics")]
    observations:diagnostics::Waiters,
    personal: bool,
    rat: rat::Hub,
    files: files::Hub,
    id: u64,
    state: State,
    endpoint: Endpoint,
    links: BTreeMap<Peer, Link>,
    io: Channel,
    policy: Policy,
    policy_order: u64,
    history: history::History,
    aid: Aid,
    pool: Scheduler,
    budget: usize,
    fork: bool,
    sent: u64,
    received: u64,
    version: u64,
    epoch: u64,
    retry_at: Option<Instant>,
    fast_retry: Option<(u64, Instant)>,
    failures: u32,
    ping: u64,
    status: Option<Arc<Status>>,
    last_report: Instant,
    report: bool,
}
pub(super) fn run(
    start: Start,
    policy: Policy,
    pool: Scheduler,
    budget: usize,
    io: Channel,
    downloads: std::path::PathBuf,
) -> Result<()> {
    let id = serial()?;
    let (state, endpoint) = match start {
        Start::Host { address, doc } => {
            let host=Authority::with_shared_context(serial()?,id,doc,budget,mousedraw_workset::Context::from_stop(io.stop.clone()))?;
            let mut link = Endpoint::listen(address)?;
            let invite = Zeroizing::new(link.take_invitation().ok_or(PROTOCOL)?);
            io.send.send(Reply::Invite(invite)).map_err(|_| OFFLINE)?;
            io.wake.notify();
            (State::Host(Box::new(host)), link)
        }
        Start::Join(pass, via) => {
            let replica=Replica::with_context(id,budget,mousedraw_workset::Context::from_stop(io.stop.clone()))?;
            let link = match via {
                Some(local) => Endpoint::connect_via(&pass, local)?,
                None => Endpoint::connect(&pass)?,
            };
            (State::Guest(Box::new(replica)), link)
        }
    };
    let mut w = Worker {
        #[cfg(feature="diagnostics")]
        observations:Default::default(),
        personal: false,
        rat: rat::Hub::default(),
        files: files::Hub::new(state.host(), downloads),
        id,
        state,
        endpoint,
        links: BTreeMap::new(),
        io,
        policy: policy.sane(),
        policy_order: 0,
        history: Default::default(),
        aid: Default::default(),
        pool,
        budget,
        fork: false,
        sent: 0,
        received: 0,
        version: 0,
        epoch: 0,
        retry_at: None,
        fast_retry: None,
        failures: 0,
        ping: 0,
        status: None,
        last_report: Instant::now(),
        report: true,
    };
    w.drive();
    w.rat=rat::Hub::default();
    w.endpoint.stop();
    Ok(())
}
impl Worker {
    fn drive(&mut self) {
        while !self.io.stop.load(Ordering::Acquire) {
            let mut awake = false;
            for _ in 0..6 {
                match self.io.rx.try_recv() {
                    Ok(cmd) => {
                        self.command(cmd);
                        awake = true;
                    }
                    Err(mpsc::TryRecvError::Disconnected) => return,
                    _ => break,
                }
            }
            for _ in 0..18 {
                if self.io.stop.load(Ordering::Acquire) {
                    return;
                }
                let event = match self.endpoint.poll_recv(&mut Context::from_waker(&self.io.network)) {
                    Poll::Ready(Some(event)) => event,
                    Poll::Pending => break,
                    Poll::Ready(None) => return,
                };
                awake = true;
                self.event(event);
            }
            self.pump();
            if let Err(reason)=self.rat.poll(&mut self.links){
                self.hint(reason);
                self.report=true;
            }
            match self.files.poll(&mut self.links, &self.pool, self.budget) {
                Ok(updates) => {
                    for update in updates {
                        self.library(update);
                    }
                }
                Err(e) => self.library(files::Update::Error(e)),
            }
            match self.aid.poll(&mut self.links) {
                Ok(Some((task, doc))) => self.product(task.name(), doc),
                Err(e) => self.hint(e),
                _ => {}
            }
            self.status();
            // Both the UI and transport interrupt the same wait. Timers
            // remain for retransmission, pacing and local service tickets.
            if !awake {
                match self.io.rx.recv_timeout(self.next_poll(Instant::now())) {
                    Ok(cmd) => self.command(cmd),
                    Err(mpsc::RecvTimeoutError::Disconnected) => return,
                    _ => {}
                }
            }
        }
    }
    fn next_poll(&self, now: Instant) -> Duration {
        if self.links.values().any(|l| l.bytes > 0) {
            return Duration::from_millis(1);
        }
        if self.files.polling() || self.rat.polling() || self.aid.polling() || self.report {
            return Duration::from_millis(5);
        }
        // Idle sessions need no periodic work between real deadlines. The
        // transport, local commands and Session::drop all wake this wait.
        let mut due = now + Duration::from_secs(120);
        for at in [self.retry_at, self.files.deadline(), self.aid.deadline()].into_iter().flatten() {
            due = due.min(at);
        }
        if self.status.as_ref().is_some_and(|s| s.sent != self.sent || s.received != self.received) {
            due = due.min(self.last_report + STATUS_PERIOD);
        }
        for l in self.links.values() {
            due = due.min(l.next_heartbeat());
            if l.device.is_none() || l.awaiting_policy {
                continue;
            }
            if l.policy.mode == Mode::Interval {
                due = due.min(l.due);
            }
            if let State::Guest(r) = &self.state
                && (l.policy.continuous() || l.forced || l.through.is_some())
                && r.conflict().is_none()
            {
                due = due.min(l.reconcile_at(r.pending()));
            }
        }
        due.saturating_duration_since(now)
    }
    fn hint(&self, msg: impl Into<String>) {
        let _ = self.io.send.try_send(Reply::Hint(msg.into()));
        self.io.wake.notify();
    }
    fn library(&self, update: files::Update) {
        if self.io.send.send(Reply::Files(update)).is_ok() {
            self.io.wake.notify();
        }
    }
    fn product(&self, label: &str, doc: Document) {
        // Preserve this result even when the UI is briefly occluded. The UI
        // never waits for the worker and dropping its receiver cancels a send.
        let _ = self
            .io
            .send
            .send(Reply::Product(label.into(), Box::new(doc)));
        self.io.wake.notify();
    }
    fn status(&mut self) {
        if !self.report && self.last_report.elapsed() < STATUS_PERIOD {
            return;
        }
        self.report = false;
        self.last_report = Instant::now();
        let devices: Vec<_> = self
            .links
            .values()
            .filter(|l| l.device.is_some())
            .map(|l| l.id)
            .collect();
        let stats = self.state.stats();
        let mut handoff = handoff::Snapshot {
            version: self.version,
            ..Default::default()
        };
        for l in self.links.values_mut() {
            if l.handoff == handoff::Capability::Ready && l.device.is_some() {
                handoff.eligible.push(l.id);
                if let Some(place) = l.place {
                    if place.revision == stats.revision && stats.pending == 0
                        && !self.fork && self.state.conflict().is_none()
                    {
                        handoff.offers.push((l.id, place));
                    } else {
                        l.place = None;
                    }
                }
            }
        }
        let status = Status {
            guest_policy: (!self.state.host()).then_some((self.policy_order, self.policy)),
            handoff,
            connected: devices.len(),
            rat: self.rat.snapshot(&self.links),
            online: self.state.host() || !devices.is_empty(),
            stats,
            sent: self.sent,
            received: self.received,
            serial: self.epoch,
            device_policies: self.links.values()
                .filter(|l| l.device.is_some() && l.policy != self.policy)
                .map(|l| (l.id, l.policy)).collect(),
            devices,
            history: self.history.counts(),
            local_conflict: self.fork || matches!(&self.state, State::Guest(r) if r.has_local_conflict()),
            conflict: self.state.conflict().map(|s| s.chars().take(256).collect()),
            allowed: self.aid.allowed,
            task: self.aid.progress(),
            latency: self
                .links
                .values()
                .filter_map(|l| l.latency)
                .max()
                .map(|d| d.as_millis() as u64),
            congested: self.links.values().any(|l| l.congested),
        };
        if self.status.as_deref() != Some(&status) {
            let status = Arc::new(status);
            if self.io.send.try_send(Reply::Status(status.clone())).is_ok() {
                self.status = Some(status);
                self.io.wake.notify();
            } else {
                self.report = true;
            }
        }
    }
    fn command(&mut self, cmd: Cmd) {
        if matches!(cmd, Cmd::NetworkReady) {
            return;
        }
        self.report = true;
        if let Err(e) = self.handle(cmd) {
            self.hint(e);
        }
    }
    fn handle(&mut self, cmd: Cmd) -> Result<()> {
        match cmd {
            Cmd::SendPlace(request) => {
                let stats = self.state.stats();
                let link = self.links.get_mut(&request.peer).ok_or(OFFLINE)?;
                if link.handoff != handoff::Capability::Ready || link.device.is_none()
                    || self.epoch != request.epoch || self.version != request.version
                    || request.place.revision != stats.revision || stats.pending != 0
                    || self.fork || self.state.conflict().is_some()
                    || !self.state.doc().is_some_and(|doc| request.place.matches(doc))
                {
                    return Err("工程或连接已变化，请同步后重新发送接画位置".into());
                }
                link.signal(Note::Place(request.place))?;
                self.hint("接画位置已加入发送队列");
            }
            Cmd::DismissPlace(peer, place) => {
                if let Some(l) = self.links.get_mut(&peer) && l.place == Some(place) {
                    l.place = None;
                }
            }
            Cmd::Rat(action) if self.state.host()=>{
                self.rat.command(action,&mut self.links,self.budget)?;
            }
            Cmd::Personal(enabled) => {
                self.personal = enabled;
            }
            Cmd::Files(cmd) => {
                if let Err(why) = self.files.command(cmd, &mut self.links) {
                    self.library(files::Update::Error(why));
                }
            }
            Cmd::Edit(change) => self.edit(*change)?,
            Cmd::Step(redo) => self.step(redo)?,
            Cmd::Fork => self.resolve()?,
            Cmd::Retry => {
                if let State::Guest(r) = &mut self.state {
                    if r.has_local_conflict() || r.conflict().is_none() {
                        r.retry()?;
                        self.publish();
                    }
                }
                self.sync()?;
            }
            Cmd::Policy(policy) => {
                self.policy_order = self.policy_order.wrapping_add(1);
                self.policy = policy.sane();
                for link in self.links.values_mut() {
                    link.change(self.policy);
                    if !self.state.host() {
                        // The guest hello is already in the same ordered outbox.
                        link.opening_policy = false;
                        link.signal(Note::Policy(self.policy))?;
                    } else if link.announced {
                        link.confirm_policy = false;
                        link.signal(Note::Policy(self.policy))?;
                    } else if !link.opening_policy {
                        link.confirm_policy = true;
                    }
                }
            }
            Cmd::Sync => self.sync()?,
            Cmd::Permit(enabled) if self.state.host() => {
                self.aid.allowed = enabled;
                if !enabled {
                    self.aid.cancel(&mut self.links);
                }
                for link in self.links.values_mut().filter(|l| l.device.is_some()) {
                    link.signal(Note::Assist(enabled))?;
                }
            }
            Cmd::Compute(layer, kind) if !self.state.host() => {
                let rt = Runtime {
                    doc: self.state.doc().ok_or(OFFLINE)?,
                    stats: self.state.stats(),
                    pool: &self.pool,
                    budget: self.budget,
                };
                let link = self
                    .links
                    .values_mut()
                    .find(|l| l.device.is_some())
                    .ok_or(OFFLINE)?;
                self.aid.request(link, rt, layer, kind)?;
            }
            Cmd::Cancel => self.aid.cancel(&mut self.links),
            Cmd::Reconnect if !self.state.host() && self.links.is_empty() => {
                self.retry_at = None;
                self.endpoint.reconnect()?;
            }
            Cmd::Repair => match &mut self.state {
                State::Host(h) => {
                    for l in self.links.values_mut() {
                        if let Some(id) = l.device {
                            h.repair(id)?;
                            l.forced = true;
                        }
                    }
                }
                State::Guest(r) => {
                    let l = self
                        .links
                        .values_mut()
                        .find(|l| l.device.is_some())
                        .ok_or(OFFLINE)?;
                    l.forced = true;
                    l.send(&r.resend(), self.budget)?;
                }
            },
            Cmd::Point(p) => {
                for l in self
                    .links
                    .values_mut()
                    .filter(|l| !l.awaiting_policy && l.policy.mode == Mode::Live && l.device.is_some())
                {
                    let _ = l.signal(Note::Point(self.id, p));
                }
            }
            Cmd::Kick(peer) if self.state.host() => {
                self.rat.detach(peer);
                self.endpoint.disconnect(peer);
            }
            #[cfg(test)]
            Cmd::PumpCount(sender) => {
                let _ = sender.send(self.ping);
            }
            #[cfg(any(test, feature = "peer-trial"))]
            Cmd::Break => {
                for &peer in self.links.keys() {
                    self.endpoint.disconnect(peer);
                }
            }
            _ => {}
        }
        Ok(())
    }
    fn sync(&mut self) -> Result<()> {
        for l in self.links.values_mut().filter(|l| l.device.is_some()) {
            l.forced = true;
            l.signal(Note::Pulse)?;
        }
        Ok(())
    }
}
