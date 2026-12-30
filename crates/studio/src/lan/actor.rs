use super::{
    compute::{Aid, Input, Runtime},
    packet::*,
    *,
};
use mousedraw_wire::{Endpoint, Event};
mod changes;
mod connection;
#[cfg(feature="diagnostics")]
mod diagnostics;
pub(super) struct Channel {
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
    fn mark(&mut self, before: &Document, doc: Document, replay: Option<Replay>) -> Result<()> {
        match self {
            Self::Host(h) => h.mark_from(before, doc, replay),
            Self::Guest(r) => r.mark_from(before, doc, replay),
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
    failures: u32,
    ping: u64,
    status: Option<Status>,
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
            let host=Authority::with_context(serial()?,id,*doc,budget,mousedraw_workset::Context::from_stop(io.stop.clone()))?;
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
                let Some(event) = self.endpoint.try_recv() else {
                    break;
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
            // Never spin while waiting for a peer. Commands wake this worker
            // immediately, network events are batched independently of vsync.
            if !awake {
                let ms = if self.links.is_empty() {
                    24
                } else if self.links.values().any(|l| l.bytes > 0) {
                    1
                } else {
                    5
                };
                match self.io.rx.recv_timeout(Duration::from_millis(ms)) {
                    Ok(cmd) => self.command(cmd),
                    Err(mpsc::RecvTimeoutError::Disconnected) => return,
                    _ => {}
                }
            }
        }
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
        if !self.report && self.last_report.elapsed() < Duration::from_millis(90) {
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
        let status = Status {
            connected: devices.len(),
            rat: self.rat.snapshot(&self.links),
            online: self.state.host() || !devices.is_empty(),
            stats,
            sent: self.sent,
            received: self.received,
            serial: self.epoch,
            devices,
            history: self.history.counts(),
            local_conflict: self.fork || (!self.state.host() && self.state.conflict().is_some()),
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
        if self.status.as_ref() != Some(&status) {
            if self.io.send.try_send(Reply::Status(status.clone())).is_ok() {
                self.status = Some(status);
                self.io.wake.notify();
            } else {
                self.report = true;
            }
        }
    }
    fn command(&mut self, cmd: Cmd) {
        self.report = true;
        if let Err(e) = self.handle(cmd) {
            self.hint(e);
        }
    }
    fn handle(&mut self, cmd: Cmd) -> Result<()> {
        match cmd {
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
                    r.retry()?;
                    self.publish();
                }
                self.sync()?;
            }
            Cmd::Policy(policy) => {
                self.policy = policy.sane();
                for link in self.links.values_mut() {
                    link.change(self.policy);
                    if link.device.is_some() {
                        link.signal(Note::Policy(self.policy))?;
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
                    .filter(|l| l.policy.mode == Mode::Live && l.device.is_some())
                {
                    let _ = l.signal(Note::Point(self.id, p));
                }
            }
            Cmd::Kick(peer) if self.state.host() => {
                self.rat.detach(peer);
                self.endpoint.disconnect(peer);
            }
            #[cfg(test)]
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
