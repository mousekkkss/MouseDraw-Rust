//! One brush-file consumer. Keep the bounded channels, not an idle OS thread.
use super::{Job, Reply, Result, process_file};
use crate::wake::Wake;
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, mpsc::{self, Receiver, SyncSender}},
    time::Duration,
};

const IDLE: Duration = Duration::from_secs(2);

pub(super) struct Queue {
    input: SyncSender<Job>,
    shared: Arc<Shared>,
}

struct Channels {
    jobs: Receiver<Job>,
    replies: SyncSender<Reply>,
}

struct Shared {
    data: PathBuf,
    wake: Wake,
    gate: Mutex<Gate>,
}

struct Gate {
    // A just-spawned thread is active even before it picks up the endpoints.
    active: bool,
    parked: Option<Channels>,
}

impl Queue {
    pub(super) fn new(path: &Path, wake: Wake) -> (Self, Receiver<Reply>) {
        let (input, jobs) = mpsc::sync_channel(32);
        let (replies, output) = mpsc::sync_channel(3);
        let shared = Arc::new(Shared::new(path.to_owned(), wake, Channels { jobs, replies }));
        (Self { input, shared }, output)
    }

    pub(super) fn reset(&mut self) -> Receiver<Reply> {
        let (queue, output) = Self::new(&self.shared.data, self.shared.wake.clone());
        *self = queue;
        output
    }

    pub(super) fn try_send(&self, job: Job) -> Result<()> {
        self.submit(job, |shared| {
            std::thread::Builder::new().name("brush-files".into())
                .spawn(move || shared.run(IDLE)).map(drop)
        })
    }

    fn submit(&self, job: Job, start: impl FnOnce(Arc<Shared>) -> std::io::Result<()>) -> Result<()> {
        // This is the same gate as the worker's final empty check. No disk
        // access, blocking send, callback or worker join occurs under it.
        let mut gate = self.shared.lock();
        if !gate.active {
            // Leave both endpoints parked on spawn failure. No job has been
            // accepted, and the next submission can attempt to start again.
            start(self.shared.clone()).map_err(|_| "无法启动笔刷文件任务，请稍后重试")?;
            gate.active = true;
        }
        let sent = self.input.try_send(job);
        drop(gate);
        sent.map_err(|error| match error {
            mpsc::TrySendError::Full(_) => "笔刷队列繁忙，请稍后再试".into(),
            mpsc::TrySendError::Disconnected(_) => "笔刷任务意外中断，请检查处理结果。".into(),
        })
    }

    #[cfg(test)]
    pub(super) fn direct(&mut self, input: SyncSender<Job>) {
        // The binding test drives its own synchronous consumer.
        self.input = input;
        *self.shared.lock() = Gate { active: true, parked: None };
    }
}

struct OnDisconnect(Option<Wake>);
impl Drop for OnDisconnect {
    fn drop(&mut self) {
        if let Some(wake) = &self.0 { wake.notify(); }
    }
}

impl Shared {
    fn new(data: PathBuf, wake: Wake, channels: Channels) -> Self {
        Self { data, wake, gate: Mutex::new(Gate { active: false, parked: Some(channels) }) }
    }

    fn lock(&self) -> MutexGuard<'_, Gate> {
        self.gate.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn run(&self, idle: Duration) {
        // Reverse drop order closes both endpoints before notifying on an
        // unexpected exit, even on unwind. Normal retirement keeps them live.
        let mut disconnect = OnDisconnect(Some(self.wake.clone()));
        let channels = self.lock().parked.take().expect("single file consumer");
        let dir = self.data.join("brushes");
        let Ok(mut request) = channels.jobs.recv() else { return; };
        loop {
            let scan = matches!(request, Job::Load(_));
            if !process_file(&dir, request, |packet| {
                if channels.replies.send(packet).is_err() { return false; }
                self.wake.notify();
                true
            }) { return; }

            // The only automatic request is the startup directory scan.
            // Retire immediately after it, even for a missing directory.
            // Explicit operations share one timed wait across a burst.
            if !scan {
                match channels.jobs.recv_timeout(idle) {
                    Ok(job) => { request = job; continue; }
                    Err(mpsc::RecvTimeoutError::Disconnected) => return,
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                }
            }
            let mut gate = self.lock();
            match channels.jobs.try_recv() {
                Ok(job) => request = job,
                Err(mpsc::TryRecvError::Disconnected) => return,
                Err(mpsc::TryRecvError::Empty) => {
                    gate.parked = Some(channels);
                    gate.active = false;
                    disconnect.0 = None;
                    return;
                }
            }
        }
    }
}

#[cfg(test)]
pub(super) fn worker(data: PathBuf, jobs: Receiver<Job>, replies: SyncSender<Reply>, wake: Wake) {
    Shared::new(data, wake, Channels { jobs, replies }).run(Duration::ZERO);
}

#[cfg(test)]
mod tests;
