//! LAN workbench. The UI passes only committed COW state and the true input
//! samples to a bounded, single-writer collaboration worker. Neither network
//! waits, brush replay, digesting nor encoding occur in pen event handlers.
mod actor;
mod compute;
mod files;
mod handoff;
mod history;
mod packet;
mod panel;
mod rat;
#[cfg(any(test, feature = "peer-trial"))]
pub(crate) mod tests;
mod workbench;

use crate::desk::Desk;
#[cfg(feature="diagnostics")]
use crate::paint::diagnostics::network::{Probe,Outcome};
use mousedraw_assist::Task;
use mousedraw_canvas::Document;
use mousedraw_coop::{Authority, Message, Mode, Replay, Replica, Stats};
use mousedraw_wire::Peer;
use mousedraw_workset::{Scheduler, Ticket};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, VecDeque},
    net::{IpAddr, SocketAddr},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender, TrySendError},
    },
    time::{Duration, Instant},
};
use zeroize::{Zeroize, Zeroizing};

type Result<T> = std::result::Result<T, String>;
const FULL: &str = "等待前面的同步操作完成。本机内容会继续保留";
const OFFLINE: &str = "协作通道已关闭，本机画面仍然保留";
const SNAPSHOT_BUSY: &str = "协作工作内存不足，本机修改已保留，稍后自动重试";
fn serial() -> Result<u64> {
    let mut bytes = [0u8; 8];
    getrandom::fill(&mut bytes).map_err(|_| "无法创建本次协作标识")?;
    Ok(u64::from_le_bytes(bytes).max(1))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Policy {
    mode: Mode,
    seconds: u32,
}
impl Default for Policy {
    fn default() -> Self {
        Self {
            mode: Mode::Live,
            seconds: 60,
        }
    }
}
impl Policy {
    fn sane(mut self) -> Self {
        self.seconds = self.seconds.clamp(1, 86400);
        self
    }
    fn interval(self) -> Duration {
        Duration::from_secs(self.sane().seconds as u64)
    }
    // Only the initial capability packet is automatic. Honor a pause
    // selected by either participant, otherwise use the longer interval.
    // Once online, an explicit change still controls this particular link.
    fn at_join(self, peer: Self) -> Self {
        let rank = |policy: Self| match policy.mode {
            Mode::Once | Mode::Manual => (3, 0),
            Mode::Interval => (2, policy.seconds),
            Mode::Stroke => (1, 0),
            Mode::Live => (0, 0),
        };
        let (local, peer) = (self.sane(), peer.sane());
        if rank(local) > rank(peer) { local } else { peer }
    }
    fn continuous(self) -> bool {
        matches!(self.mode, Mode::Live | Mode::Stroke)
    }
}

enum Start {
    Host {
        address: SocketAddr,
        doc: Arc<Document>,
    },
    Join(Zeroizing<String>, Option<IpAddr>),
}
struct Local {
    #[cfg(feature="diagnostics")]
    diagnostic:Option<Probe>,
    before: Arc<Document>,
    doc: Arc<Document>,
    stroke: Option<Replay>,
    epoch: u64,
    observed: u64,
}
enum Cmd {
    NetworkReady,
    SendPlace(handoff::SendPlace),
    DismissPlace(Peer, handoff::Place),
    Files(files::User),
    Rat(rat::Action),
    Personal(bool),
    Edit(Box<Local>),
    Policy(Policy),
    Point(Option<[f32; 2]>),
    Sync,
    Reconnect,
    Repair,
    Retry,
    Fork,
    Step(bool),
    Permit(bool),
    Compute(u64, Task),
    Cancel,
    Kick(Peer),
    #[cfg(any(test, feature = "peer-trial"))]
    Break,
    #[cfg(test)]
    PumpCount(mpsc::Sender<u64>),
}
#[derive(Default, Clone, PartialEq)]
struct Status {
    // The latest agreement is part of the retried status. Never drop
    // a mode change when a burst fills the bounded reply mailbox.
    guest_policy: Option<(u64, Policy)>,
    handoff: handoff::Snapshot,
    connected: usize,
    rat: rat::Snapshot,
    stats: Stats,
    sent: u64,
    received: u64,
    latency: Option<u64>,
    devices: Vec<Peer>,
    device_policies: Vec<(Peer, Policy)>,
    congested: bool,
    conflict: Option<String>,
    local_conflict: bool,
    history: [usize; 2],
    allowed: bool,
    task: Option<String>,
    online: bool,
    serial: u64,
}
struct Visible {
    doc: Arc<Document>,
    epoch: u64,
    serial: u64,
}
// A newer view can supersede an older view but never the local branch the
// user explicitly kept. Both travel under one lock, independently of the
// bounded status / service reply queue.
#[derive(Default)]
struct Delivery {
    latest: Option<Visible>,
    original: Option<Box<Document>>,
}
impl Delivery {
    fn publish(&mut self, view: Visible, original: Option<Box<Document>>) -> Option<Visible> {
        if let Some(doc) = original {
            debug_assert!(self.original.is_none());
            self.original = Some(doc);
        }
        self.latest.replace(view)
    }

    // A rejected tab reservation keeps both the local branch and the
    // latest coalesced view pending.
    fn collect(&mut self, reserve: impl FnOnce() -> bool) -> Option<Self> {
        if self.original.is_some() && !reserve() {
            return None;
        }
        Some(std::mem::take(self))
    }
}
type Inbox = Arc<Mutex<Delivery>>;
enum Reply {
    Files(files::Update),
    Invite(Zeroizing<String>),
    // Keep frequent cursor messages small. The actor, UI and panel
    // share one immutable snapshot until a field actually changes.
    Status(Arc<Status>),
    Hint(String),
    Point(u64, Option<[f32; 2]>),
    Product(String, Box<Document>),
    Fault(String),
}
struct Session {
    host: bool,
    policy_order: std::cell::Cell<u64>,
    key: Option<u64>,
    cmd: SyncSender<Cmd>,
    replies: Receiver<Reply>,
    stop: Arc<AtomicBool>,
    inbox: Inbox,
    received: Option<Visible>,
    status: Arc<Status>,
    seen: u64,
    epoch: u64,
    baseline: Option<(u64, Arc<Document>)>,
    waiting: Option<Box<Local>>,
    uncaptured: bool,
    retry_display: bool,
    last_touch: Option<Instant>,
    in_contact: bool,
}
impl Session {
    fn action(&self, cmd: Cmd) -> Result<()> {
        if (self.uncaptured || self.waiting.is_some())
            && matches!(cmd, Cmd::Step(_) | Cmd::Sync | Cmd::Retry | Cmd::Fork | Cmd::SendPlace(_))
        {
            return Err(FULL.into());
        }
        let changes_policy = matches!(cmd, Cmd::Policy(_));
        self.cmd.try_send(cmd).map_err(|e| match e {
            TrySendError::Full(_) => FULL.to_string(),
            TrySendError::Disconnected(_) => OFFLINE.to_string(),
        })?;
        if changes_policy {
            self.policy_order.set(self.policy_order.get().wrapping_add(1));
        }
        Ok(())
    }
    fn start(
        first: Start,
        policy: Policy,
        pool: Scheduler,
        budget: usize,
        wake: crate::wake::Wake,
        downloads: std::path::PathBuf,
    ) -> Result<Self> {
        let (tx, rx) = mpsc::sync_channel(12);
        let (send, recv) = mpsc::sync_channel(24);
        let inbox = Inbox::default();
        let stop = Arc::new(AtomicBool::new(false));
        let channel = actor::Channel {
            network: actor::network_waker(tx.clone()),
            rx,
            send: send.clone(),
            inbox: inbox.clone(),
            stop: stop.clone(),
            wake: wake.clone(),
        };
        let host = matches!(first, Start::Host { .. });
        std::thread::Builder::new()
            .name("project-sync".into())
            .spawn(move || {
                if let Err(why) = actor::run(first, policy, pool, budget, channel, downloads) {
                    let _ = send.send(Reply::Fault(why));
                    wake.notify();
                }
            })
            .map_err(|_| "无法启动协作线程")?;
        Ok(Self {
            host,
            policy_order: Default::default(),
            key: None,
            cmd: tx,
            replies: recv,
            stop,
            inbox,
            received: None,
            status: Arc::default(),
            seen: 0,
            epoch: 0,
            baseline: None,
            waiting: None,
            uncaptured: false,
            retry_display: false,
            last_touch: None,
            in_contact: false,
        })
    }
    fn queue(&mut self, state: u64, doc: Document, stroke: Option<Replay>,
        #[cfg(feature="diagnostics")] diagnostic:Option<Probe>) {
        let doc = Arc::new(doc);
        let Some((prior, before)) = self.baseline.replace((state, doc.clone())) else {
            #[cfg(feature="diagnostics")]
            if let Some(probe)=diagnostic{probe.finish(Outcome::NoOperation);}
            return;
        };
        // An unrecorded stroke, multi-contact edit, or a refused snapshot
        // cannot be represented by just the latest pen trajectory.
        let stroke = if !self.uncaptured && prior.checked_add(1) == Some(state) {
            stroke
        } else {
            None
        };
        self.epoch += 1;
        if let Some(last) = &mut self.waiting {
            // Preserve both ends if the collaboration worker falls behind.
            // Never drop a committed suffix, and never replay a partial stroke.
            last.doc = doc;
            last.epoch = self.epoch;
            last.stroke = None;
            #[cfg(feature="diagnostics")]
            if let Some(old)=std::mem::replace(&mut last.diagnostic,diagnostic){
                old.finish(Outcome::Superseded);
            }
        } else {
            self.waiting = Some(Box::new(Local {
                #[cfg(feature="diagnostics")]
                diagnostic,
                before,
                doc,
                epoch: self.epoch,
                observed: self.seen,
                stroke,
            }));
        }
        self.flush();
    }
    fn flush(&mut self) {
        if let Some(edit) = self.waiting.take()
            && let Err(e) = self.cmd.try_send(Cmd::Edit(edit))
            && let TrySendError::Full(Cmd::Edit(edit)) | TrySendError::Disconnected(Cmd::Edit(edit)) =
                e
        {
            self.waiting = Some(edit);
        }
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let _ = self.cmd.try_send(Cmd::NetworkReady);
    }
}

struct Cursor {
    at: [f32; 2],
    when: Instant,
}
pub struct Lan {
    files: files::Library,
    rat_local: Option<rat::Service>,
    pub open: bool,
    personal: bool,
    closing: Option<bool>,
    policy: Policy,
    session: Option<Session>,
    peers: BTreeMap<u64, Cursor>,
    invitation: Zeroizing<String>,
    address: String,
    key: Zeroizing<String>,
    ipv6: Option<IpAddr>,
    route: Option<IpAddr>,
    local: Vec<IpAddr>,
    scan: Option<Ticket<Vec<IpAddr>>>,
    show_code: bool,
    code: Option<qrcode::QrCode>,
    paste: bool,
    camera: bool,
    hint: String,
    stop_confirm: bool,
    confirm_fork: bool,
    minutes: bool,
    product: Option<(String, Box<Document>)>,
    client: bool,
}
impl Default for Lan {
    fn default() -> Self {
        Self {
            files: Default::default(),
            rat_local: None,
            open: false,
            personal: false,
            closing: None,
            policy: Policy::default(),
            session: None,
            peers: Default::default(),
            invitation: Zeroizing::default(),
            address: String::new(),
            key: Zeroizing::default(),
            ipv6: None,
            route: None,
            local: vec![],
            scan: None,
            show_code: false,
            code: None,
            paste: false,
            camera: false,
            hint: String::new(),
            stop_confirm: false,
            confirm_fork: false,
            minutes: true,
            product: None,
            client: false,
        }
    }
}
impl Lan {
    pub fn key(&self) -> Option<u64> {
        self.session.as_ref().and_then(|s| s.key)
    }
    pub fn sharing(&self, key: u64) -> bool {
        self.key() == Some(key)
    }
    fn command(&mut self, cmd: Cmd) -> bool {
        let Some(s) = self.session.as_ref() else {
            return false;
        };
        match s.action(cmd) {
            Ok(()) => true,
            Err(e) => {
                self.hint = e;
                false
            }
        }
    }
    pub fn history(&self, key: u64, redo: bool) -> Option<bool> {
        self.session
            .as_ref()
            .filter(|s| s.key == Some(key))
            .map(|s| {
                s.status.history[usize::from(redo)] > 0
                    || (!redo && (s.uncaptured || s.status.serial != s.epoch))
            })
    }
    pub fn active(&self) -> bool {
        self.session.is_some()
    }
    pub fn confirm_before_close(&mut self, key: u64, all: bool) -> bool {
        if self.active() && (all || self.sharing(key)) {
            self.closing = Some(all);
            self.stop_confirm = true;
            self.open = true;
            true
        } else {
            false
        }
    }
    pub fn pairing(&mut self, text: Option<String>) {
        self.camera = false;
        self.paste = false;
        if !self.open || self.active() {
            return;
        }
        let Some(s) = text.map(Zeroizing::new) else {
            return;
        };
        let mut parts = s.trim().split('|');
        if s.len() <= 192
            && parts.next() == Some("mdraw-lan-v1")
            && let (Some(addr), Some(key), None) = (parts.next(), parts.next(), parts.next())
            && addr.parse::<SocketAddr>().is_ok()
            && key.len() == 43
            && key.is_ascii()
        {
            self.address = addr.to_string();
            self.key.zeroize();
            self.key.push_str(key);
            self.hint = "已读取配对信息，请核对电脑地址后连接".into();
        } else {
            self.hint = "无法识别配对信息，请使用这台电脑本次生成的完整连接信息".into();
        }
    }
    pub fn paste(&mut self, s: String) -> Option<String> {
        if self.paste || (self.open && !self.active() && s.trim().starts_with("mdraw-lan-v1|")) {
            self.pairing(Some(s));
            None
        } else {
            Some(s)
        }
    }
    pub fn hide(&mut self) {
        self.closing = None;
        self.open = false;
        self.paste = false;
        self.camera = false;
        self.show_code = false;
        self.key.zeroize();
        self.code = None;
        self.stop_confirm = false;
        self.confirm_fork = false;
    }
}
