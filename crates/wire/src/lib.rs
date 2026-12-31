//! Explicit private-network collaboration links. One background runtime per
//! endpoint; no listener, connection attempt, discovery or file access unless
//! the caller explicitly requests it. Protocol revisions and replay belong to
//! the application. A Peer identifies one authenticated connection only.

#![forbid(unsafe_code)]

mod address;
mod framing;
mod quota;
mod session;
mod worker;

#[cfg(test)]
mod tests;

pub use address::addresses;

use address::Access;
use quota::{Outgoing, Queued, Quota};
use std::{
    collections::HashMap,
    fmt,
    net::{IpAddr, SocketAddr, TcpListener},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread::{self, JoinHandle},
};
use tokio::sync::{Semaphore, mpsc, oneshot};
use zeroize::Zeroizing;

pub const MAX_MESSAGE: usize = 16 << 20;
pub const MAX_PEERS: usize = 8;
pub type Peer = u64;

pub enum Event {
    Connected {
        peer: Peer,
    },
    Message {
        peer: Peer,
        bytes: Vec<u8>,
    },
    Disconnected {
        peer: Peer,
        reason: String,
    },
    /// A dial failed before authentication, or the endpoint itself stopped.
    Failed(String),
}

pub enum SendError {
    Busy(Vec<u8>),
    Oversize(Vec<u8>),
    Offline(Vec<u8>),
}

impl fmt::Debug for SendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (name, bytes) = match self {
            Self::Busy(b) => ("Busy", b),
            Self::Oversize(b) => ("Oversize", b),
            Self::Offline(b) => ("Offline", b),
        };
        f.debug_struct(name).field("size", &bytes.len()).finish()
    }
}

impl SendError {
    pub fn into_bytes(self) -> Vec<u8> {
        match self {
            Self::Busy(bytes) | Self::Oversize(bytes) | Self::Offline(bytes) => bytes,
        }
    }
}

impl fmt::Display for SendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let reason = match self {
            Self::Busy(_) => "协作发送队列已满，请稍后重试",
            Self::Oversize(_) => "协作消息过大，请分片后发送",
            Self::Offline(_) => "协作端已离线",
        };
        f.write_str(reason)
    }
}

impl std::error::Error for SendError {}

type WireResult<T> = Result<T, &'static str>;
const STOPPED: &str = "局域网协作已关闭";
const INITIALIZE: &str = "无法启动局域网协作后台任务";
const EVENTS: usize = MAX_PEERS * (quota::SLOTS + 4) + 32;

fn lock<T>(mu: &Mutex<T>) -> MutexGuard<'_, T> {
    mu.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

struct Route {
    queue: mpsc::Sender<Outgoing>,
    quota: Quota,
    cancel: oneshot::Sender<()>,
}

struct Shared {
    routes: Mutex<HashMap<Peer, Route>>,
    events: mpsc::Sender<Queued>,
    sending: Arc<Semaphore>,
    receiving: Arc<Semaphore>,
    seats: Arc<Semaphore>,
    next: AtomicU64,
    stopped: AtomicBool,
    busy: AtomicBool,
}

enum Mode {
    Listen(TcpListener),
    Dial(mpsc::Receiver<()>),
}

/// Neither the endpoint nor its credentials implement Debug or serialization.
/// Dropping the endpoint closes sockets, joins its worker and drops queued data.
pub struct Endpoint {
    local: Option<SocketAddr>,
    invitation: Mutex<Option<Zeroizing<String>>>,
    reconnect: Option<mpsc::Sender<()>>,
    events: Mutex<mpsc::Receiver<Queued>>,
    shared: Arc<Shared>,
    shutdown: Mutex<Option<oneshot::Sender<()>>>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl Endpoint {
    /// Bind to one concrete local IP. Port zero asks the OS for a free port.
    /// Each call creates an independent random credential for this session.
    pub fn listen(bind: SocketAddr) -> Result<Self, String> {
        let listener = TcpListener::bind(address::binding(bind)?)
            .map_err(|_| "无法监听所选地址，请检查本机网卡、端口和网络权限")?;
        listener.set_nonblocking(true).map_err(|_| INITIALIZE)?;
        let local = listener.local_addr().map_err(|_| INITIALIZE)?;
        let access = Access::fresh(local)?;
        Self::launch(Mode::Listen(listener), access, None)
    }

    /// Parse an invitation and schedule one connection attempt. The result
    /// arrives as Connected or Failed; dialing never blocks the drawing thread.
    pub fn connect(invite: &str) -> Result<Self, String> {
        Self::dial(Access::parse(invite, None)?)
    }

    /// For IPv6 link-local invitations only. Choose a local link-local address
    /// when more than one active interface can carry the connection.
    pub fn connect_via(invite: &str, local_ip: IpAddr) -> Result<Self, String> {
        Self::dial(Access::parse(invite, Some(local_ip))?)
    }

    fn dial(access: Access) -> Result<Self, String> {
        let (tx, rx) = mpsc::channel(1);
        Self::launch(Mode::Dial(rx), access, Some(tx))
    }

    fn launch(
        mode: Mode,
        access: Access,
        reconnect: Option<mpsc::Sender<()>>,
    ) -> Result<Self, String> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_io()
            .enable_time()
            .build()
            .map_err(|_| INITIALIZE)?;
        let client = reconnect.is_some();
        let local = (!client).then_some(access.target);
        let invitation = (!client).then(|| access.invitation());
        let (events, incoming) = mpsc::channel(EVENTS);
        let (shutdown, halt) = oneshot::channel();
        let bytes = if client {
            quota::PER_PEER
        } else {
            quota::GLOBAL
        };
        let shared = Arc::new(Shared {
            routes: Mutex::new(HashMap::new()),
            events,
            sending: Arc::new(Semaphore::new(bytes)),
            receiving: Arc::new(Semaphore::new(bytes)),
            seats: Arc::new(Semaphore::new(if client { 1 } else { MAX_PEERS })),
            next: AtomicU64::new(1),
            stopped: AtomicBool::new(false),
            busy: AtomicBool::new(client),
        });
        let state = shared.clone();
        let thread = thread::Builder::new()
            .name("MouseDraw LAN".into())
            .spawn(move || {
                runtime.block_on(async {
                    let result = tokio::select! {
                        biased;
                        _ = halt => Ok(()),
                        result = worker::run(mode, access, state.clone()) => result,
                    };
                    if let Err(e) = result {
                        let _ = state.events.try_send(Event::Failed(e.into()).into());
                    }
                });
                state.stopped.store(true, Ordering::Release);
                lock(&state.routes).clear();
            })
            .map_err(|_| INITIALIZE)?;
        Ok(Self {
            local,
            invitation: Mutex::new(invitation),
            reconnect,
            events: Mutex::new(incoming),
            shared,
            shutdown: Mutex::new(Some(shutdown)),
            thread: Mutex::new(Some(thread)),
        })
    }

    /// Bound listening address, including the port selected for a zero bind.
    /// Clients have no accepting socket.
    pub fn local_addr(&self) -> Option<SocketAddr> {
        self.local
    }

    /// Transfer the host's one copy of the invitation text to the UI.
    /// Treat the result as a password. Never log, serialize or persist it.
    pub fn take_invitation(&mut self) -> Option<String> {
        if self.shared.stopped.load(Ordering::Acquire) {
            return None;
        }
        lock(&self.invitation)
            .take()
            .map(|mut text| std::mem::take(&mut *text))
    }

    pub fn try_recv(&self) -> Option<Event> {
        lock(&self.events)
            .try_recv()
            .ok()
            .map(|queued| queued.event)
    }

    /// Like try_recv, but register the single consumer's waker atomically
    /// with checking the queue. The network thread never waits for the UI.
    pub fn poll_recv(&self, cx: &mut std::task::Context<'_>) -> std::task::Poll<Option<Event>> {
        lock(&self.events)
            .poll_recv(cx)
            .map(|item| item.map(|queued| queued.event))
    }

    /// Nonblocking FIFO acceptance, not a delivery receipt. Errors return
    /// ownership of the original buffer for caller-managed retry or merging.
    pub fn send(&self, peer: Peer, bytes: Vec<u8>) -> Result<(), SendError> {
        if bytes.len() > MAX_MESSAGE || bytes.capacity() > quota::PER_PEER {
            return Err(SendError::Oversize(bytes));
        }
        let routes = lock(&self.shared.routes);
        let Some(route) = routes.get(&peer) else {
            return Err(SendError::Offline(bytes));
        };
        if self.shared.stopped.load(Ordering::Acquire) {
            return Err(SendError::Offline(bytes));
        }
        let Some(hold) = route.quota.try_acquire(bytes.capacity()) else {
            return Err(SendError::Busy(bytes));
        };
        match route.queue.try_send(Outgoing { bytes, _hold: hold }) {
            Ok(()) => Ok(()),
            Err(mpsc::error::TrySendError::Full(item)) => Err(SendError::Busy(item.bytes)),
            Err(mpsc::error::TrySendError::Closed(item)) => Err(SendError::Offline(item.bytes)),
        }
    }

    pub fn disconnect(&self, peer: Peer) {
        if let Some(route) = lock(&self.shared.routes).remove(&peer) {
            let _ = route.cancel.send(());
        }
    }

    /// Start exactly one new connection using the same in-memory invitation.
    /// Every successful attempt receives a fresh, non-reused Peer.
    pub fn reconnect(&self) -> Result<(), String> {
        if self.shared.stopped.load(Ordering::Acquire) {
            return Err(STOPPED.into());
        }
        let request = self
            .reconnect
            .as_ref()
            .ok_or("只有加入分享的一端可以重连")?;
        self.shared
            .busy
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| "当前已连接或正在连接")?;
        if request.try_send(()).is_err() {
            self.shared.busy.store(false, Ordering::Release);
            return Err(STOPPED.into());
        }
        Ok(())
    }

    /// Interrupt pending handshakes and all active reads/writes. The worker
    /// owns no blocking network operations and does not await the UI on exit.
    pub fn stop(&self) {
        self.shared.stopped.store(true, Ordering::Release);
        lock(&self.invitation).take();
        if let Some(tx) = lock(&self.shutdown).take() {
            let _ = tx.send(());
        }
        let mut thread = lock(&self.thread);
        if let Some(worker) = thread.take() {
            let _ = worker.join();
        }
        lock(&self.shared.routes).clear();
        let mut rx = lock(&self.events);
        rx.close();
        while rx.try_recv().is_ok() {}
    }
}

impl Drop for Endpoint {
    fn drop(&mut self) {
        self.stop();
    }
}
