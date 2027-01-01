//! A single outstanding swap-chain request, never a prefetch. Only the
//! blocking read crosses threads. The render owner keeps configuration,
//! presentation, error recovery and destruction of unpresented frames.
use std::{
    io,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    task::Poll,
    thread::{self, JoinHandle},
};

type Wake = Arc<dyn Fn() + Send + Sync + 'static>;
const IDLE: u8 = 0;
const REQUESTED: u8 = 1;
const READY: u8 = 2;
const STOP: u8 = 3;

pub(super) struct Lane<S, T> {
    enabled: bool,
    read: fn(&S) -> T,
    worker: Option<Worker<S, T>>,
    #[cfg(feature = "device-trial")]
    pub(super) completed: Option<[std::time::Instant; 2]>,
}

struct Reply<T> {
    value: Result<T, ()>,
    #[cfg(feature = "device-trial")]
    clock: [std::time::Instant; 2],
}

impl<S: Send + Sync + 'static, T: Send + 'static> Lane<S, T> {
    pub(super) fn new(enabled: bool, read: fn(&S) -> T) -> Self {
        Self {
            enabled, read, worker: None,
            #[cfg(feature = "device-trial")]
            completed: None,
        }
    }

    pub(super) fn cancel(&mut self) {
        self.worker = None;
    }

    pub(super) fn ready(&self) -> bool {
        self.worker.as_ref().is_some_and(|worker| worker.state() == READY)
    }

    fn start(&mut self, spawn: impl FnOnce() -> io::Result<Worker<S, T>>) {
        if self.enabled && self.worker.is_none() {
            // A failed thread allocation must not become a per-frame cost.
            self.worker = spawn().ok();
            self.enabled = self.worker.is_some();
        }
    }

    pub(super) fn acquire(
        &mut self,
        source: &Arc<S>,
        wake: Option<Wake>,
        allow: bool,
    ) -> Result<Poll<T>, String> {
        #[cfg(feature = "device-trial")]
        { self.completed = None; }
        // A wake or a pressure transition can overtake the driver. Always
        // finish the original request before considering a different path.
        if let Some(worker) = &self.worker {
            match worker.state() {
                REQUESTED => return Ok(Poll::Pending),
                READY => {
                    let value = worker.result.try_recv();
                    worker.state.store(IDLE, Ordering::Release);
                    if let Ok(reply) = value && let Ok(frame) = reply.value {
                        #[cfg(feature = "device-trial")]
                        { self.completed = Some(reply.clock); }
                        return Ok(Poll::Ready(frame));
                    }
                    self.cancel();
                    return Err("绘画窗口取帧线程中断".into());
                }
                _ => {}
            }
        }
        if let Some(wake) = wake.filter(|_| self.enabled && allow) {
            let read = self.read;
            self.start(|| Worker::spawn(read));
            if let Some(worker) = &self.worker {
                worker.state.store(REQUESTED, Ordering::Release);
                if worker.request.as_ref().is_some_and(|tx| tx.try_send((source.clone(), wake)).is_ok()) {
                    return Ok(Poll::Pending);
                }
                // The request never entered the queue. Only this case and
                // startup failure can fall back before a driver result.
                self.enabled = false;
            }
        }
        self.cancel();
        Ok(Poll::Ready((self.read)(source)))
    }
}

struct Worker<S, T> {
    state: Arc<AtomicU8>,
    request: Option<SyncSender<(Arc<S>, Wake)>>,
    result: Receiver<Reply<T>>,
    thread: Option<JoinHandle<()>>,
}

impl<S: Send + Sync + 'static, T: Send + 'static> Worker<S, T> {
    fn state(&self) -> u8 {
        self.state.load(Ordering::Acquire)
    }

    fn spawn(read: fn(&S) -> T) -> io::Result<Self> {
        let state = Arc::new(AtomicU8::new(IDLE));
        let published = state.clone();
        let (request, work) = mpsc::sync_channel::<(Arc<S>, Wake)>(1);
        // The result slot must fit a complete reply even when the owner
        // is already joining this worker during an Android surface barrier.
        let (send, result) = mpsc::sync_channel(1);
        let thread = thread::Builder::new().name("surface-acquire".into()).spawn(move || {
            while let Ok((source, wake)) = work.recv() {
                if published.load(Ordering::Acquire) == STOP { break; }
                #[cfg(feature = "device-trial")]
                let start = std::time::Instant::now();
                let value = catch_unwind(AssertUnwindSafe(|| read(&source))).map_err(|_| ());
                let reply = Reply {
                    value,
                    #[cfg(feature = "device-trial")]
                    clock: [start, std::time::Instant::now()],
                };
                drop(source);
                let failed = reply.value.is_err();
                if send.send(reply).is_err() { break; }
                if published.compare_exchange(REQUESTED, READY, Ordering::Release, Ordering::Relaxed).is_err() {
                    break;
                }
                // The owner can resume as soon as it observes the signal.
                // A failed driver call must also wake it for normal recovery.
                wake();
                if failed { break; }
            }
        })?;
        Ok(Self { state, request: Some(request), result, thread: Some(thread) })
    }
}

impl<S, T> Drop for Worker<S, T> {
    fn drop(&mut self) {
        self.state.store(STOP, Ordering::Release);
        drop(self.request.take());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        // Keep the receiver alive through join. Discard any unpublished
        // or stale texture here, on the original surface owner.
        drop(self.result.try_recv());
    }
}

#[cfg(test)]
mod tests;
