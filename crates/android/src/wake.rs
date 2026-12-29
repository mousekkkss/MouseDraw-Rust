//! Coalesce background notifications until Android's render Looper consumes
//! the byte. A nameless socket pair never binds an interface or a path.
use std::{
    io::{self, ErrorKind},
    os::{fd::AsRawFd, unix::net::UnixDatagram},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

pub(crate) struct Wake {
    incoming: UnixDatagram,
    outgoing: UnixDatagram,
    pending: AtomicBool,
}

impl Wake {
    pub(crate) fn new() -> io::Result<Arc<Self>> {
        let (incoming, outgoing) = UnixDatagram::pair()?;
        incoming.set_nonblocking(true)?;
        outgoing.set_nonblocking(true)?;
        Ok(Arc::new(Self {
            incoming,
            outgoing,
            pending: AtomicBool::new(false),
        }))
    }

    /// Borrowed until the session is destroyed. Java duplicates this fd.
    pub(crate) fn reader(&self) -> i32 {
        self.incoming.as_raw_fd()
    }

    pub(crate) fn callback(self: &Arc<Self>) -> Arc<dyn Fn() + Send + Sync + 'static> {
        let weak = Arc::downgrade(self);
        Arc::new(move || {
            if let Some(wake) = weak.upgrade() {
                wake.notify();
            }
        })
    }

    fn notify(&self) {
        if self.pending.swap(true, Ordering::AcqRel) {
            return;
        }
        loop {
            match self.outgoing.send(&[1]) {
                Ok(_) => break,
                Err(err) if err.kind() == ErrorKind::Interrupted => continue,
                Err(_) => {
                    self.pending.store(false, Ordering::Release);
                    break;
                }
            }
        }
    }

    /// Clear the latch *after* the read and *before* the scheduled frame.
    /// Signals up to here are covered by that frame. Later ones get a new
    /// byte, even if sent from a worker while render() is still in progress.
    pub(crate) fn consume(&self) -> io::Result<bool> {
        loop {
            match self.incoming.recv(&mut [0]) {
                Ok(_) => {
                    let _ = self.pending.swap(false, Ordering::AcqRel);
                    return Ok(true);
                }
                Err(err) if err.kind() == ErrorKind::Interrupted => continue,
                Err(err) if err.kind() == ErrorKind::WouldBlock => return Ok(false),
                Err(err) => return Err(err),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_read_never_blocks_and_notifications_coalesce_while_hidden() {
        let wake = Wake::new().unwrap();
        assert!(wake.reader() >= 0);
        assert!(!wake.consume().unwrap());
        let signal = wake.callback();
        for _ in 0..100_000 {
            signal();
        }
        assert!(wake.consume().unwrap());
        assert!(!wake.consume().unwrap());
        signal();
        assert!(wake.consume().unwrap());
        assert!(!wake.consume().unwrap());
    }

    #[test]
    fn concurrent_workers_share_one_byte() {
        let wake = Wake::new().unwrap();
        std::thread::scope(|scope| {
            for _ in 0..8 {
                let signal = wake.callback();
                scope.spawn(move || {
                    for _ in 0..1_000 {
                        signal();
                    }
                });
            }
        });
        assert!(wake.consume().unwrap());
        assert!(!wake.consume().unwrap());
    }

    #[test]
    fn progress_during_a_frame_wakes_the_next_one() {
        let wake = Wake::new().unwrap();
        let signal = wake.callback();
        let (start, progress) = std::sync::mpsc::sync_channel(0);
        let (done, ready) = std::sync::mpsc::sync_channel(0);
        let receiver = wake.incoming.try_clone().unwrap();
        std::thread::scope(|scope| {
            scope.spawn(move || {
                for _ in progress {
                    signal();
                    done.send(()).unwrap();
                }
            });
            for _ in 0..100 {
                start.send(()).unwrap();
                ready.recv().unwrap();
                assert!(wake.consume().unwrap());
                // As on Android, reading from Rust clears readiness on
                // the duplicate descriptor monitored by the render queue.
                assert_eq!(
                    receiver.recv(&mut [0]).unwrap_err().kind(),
                    ErrorKind::WouldBlock
                );
            }
            drop(start);
        });
    }

    #[test]
    fn late_callback_does_not_keep_session_or_signal_a_new_one() {
        let wake = Wake::new().unwrap();
        let old = Arc::downgrade(&wake);
        let late = wake.callback();
        drop(wake);
        assert!(old.upgrade().is_none());
        let current = Wake::new().unwrap();
        late();
        assert!(!current.consume().unwrap());
    }
}
