//! Coalesce worker completions until the next native frame. Notify only
//! after publishing a result and clear the latch *before* draining queues.
use std::sync::{
    Arc, RwLock,
    atomic::{AtomicBool, Ordering},
};
type Callback = Arc<dyn Fn() + Send + Sync + 'static>;

#[derive(Default, Clone)]
pub(crate) struct Wake(Arc<Signal>);
#[derive(Default)]
struct Signal {
    callback: RwLock<Option<Callback>>,
    queued: AtomicBool,
    attached: AtomicBool,
}
impl Wake {
    pub fn bind(&self, f: Callback) {
        *self.0.callback.write().unwrap_or_else(|e| e.into_inner()) = Some(f);
        self.0.attached.store(true, Ordering::Release);
        self.begin();
        self.notify();
    }
    pub fn active(&self) -> bool {
        self.0.attached.load(Ordering::Acquire)
    }
    pub fn begin(&self) {
        // A second producer may have published into an already queued
        // frame without invoking the callback again. Acquire its release
        // before this frame probes the nonblocking result channels.
        self.0.queued.swap(false, Ordering::AcqRel);
    }
    pub fn notify(&self) {
        if self.active() && !self.0.queued.swap(true, Ordering::AcqRel) {
            let f = self
                .0
                .callback
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            if let Some(wake) = f {
                wake();
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU32;
    #[test]
    fn bursts_collapse_but_completion_during_a_frame_requests_the_next() {
        let wake = Wake::default();
        wake.notify();
        let count = Arc::new(AtomicU32::new(0));
        let c = count.clone();
        wake.bind(Arc::new(move || {
            c.fetch_add(1, Ordering::Relaxed);
        }));
        for _ in 0..1000 {
            wake.notify();
        }
        assert_eq!(count.load(Ordering::Relaxed), 1);
        wake.begin();
        let w = wake.clone();
        std::thread::spawn(move || {
            w.notify();
            w.notify()
        })
        .join()
        .unwrap();
        assert_eq!(count.load(Ordering::Relaxed), 2);
        wake.begin();
        wake.notify();
        assert_eq!(count.load(Ordering::Relaxed), 3);
    }
}
