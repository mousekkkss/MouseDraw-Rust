//! At most one idle set of history buffers per open spool. A directory
//! can borrow the same allocation for a later thaw, but cannot keep it
//! alive. Concurrent foreground readers never wait for a writer.
use super::{Codec, Spool, Weak};
use std::{
    ops::{Deref, DerefMut},
    sync::Mutex,
    time::{Duration, Instant},
};

const IDLE: Duration = Duration::from_secs(2);

#[derive(Default)]
pub(super) struct Pool(Mutex<Option<(Instant, Codec)>>);

pub(super) struct Workspace {
    pool: Weak<Pool>,
    value: Option<Codec>,
}

impl Workspace {
    pub(super) fn take(pool: Weak<Pool>) -> Self {
        let previous = pool.upgrade().and_then(|p| p.0.try_lock().ok()?.take());
        Self {
            pool,
            value: Some(previous.map_or_else(Codec::new, |(_, value)| value)),
        }
    }
}

impl Deref for Workspace {
    type Target = Codec;
    fn deref(&self) -> &Codec { self.value.as_ref().unwrap() }
}

impl DerefMut for Workspace {
    fn deref_mut(&mut self) -> &mut Codec { self.value.as_mut().unwrap() }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        if std::thread::panicking() { return; }
        let Some(pool) = self.pool.upgrade() else { return; };
        let Some(mut codec) = self.value.take() else { return; };
        let bytes = codec.reset_buffers();
        if bytes == 0 || bytes > 512 << 10 { return; }
        let Ok(mut slot) = pool.0.try_lock() else { return; };
        if slot.as_ref().is_some_and(|(_, idle)| idle.reserved() >= bytes) { return; }
        let discard = slot.replace((Instant::now(), codec));
        drop(slot);
        drop(discard);
    }
}

impl Spool {
    /// No UI wake while a job has sole ownership of the buffers. Its
    /// completion already schedules the next tick.
    pub fn buffer_expiry(&self) -> Option<Duration> {
        let Ok(slot) = self.buffers.0.try_lock() else { return Some(Duration::from_millis(100)); };
        slot.as_ref().map(|(at, _)| IDLE.saturating_sub(at.elapsed()))
    }

    pub fn release_buffers(&self) {
        if let Ok(mut slot) = self.buffers.0.try_lock() {
            let discard = slot.take();
            drop(slot);
            drop(discard);
        }
    }

    pub(super) fn expire_buffers(&self) {
        if let Ok(mut slot) = self.buffers.0.try_lock()
            && slot.as_ref().is_some_and(|(at, _)| at.elapsed() >= IDLE)
        {
            let discard = slot.take();
            drop(slot);
            drop(discard);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use super::{Duration, IDLE};
    use mousedraw_canvas::{Depth, PIXELS};
    use tempfile::tempdir;

    #[test]
    fn the_history_buffer_is_disposable_and_cannot_hold_an_archive_or_directory() {
        let dir = tempdir().unwrap();
        let disk = Spool::new(dir.path(), 4 << 20).unwrap();
        let mut doc = Document::new(256, 256, Depth::Sixteen).unwrap();
        let data = (0..PIXELS).map(|i| [1, i as u16, !i as u16, 15]).collect();
        doc.active_mut().pixels.set([0, 0], Some(Arc::new(Tile::from_pixels(data).unwrap())));
        let ctx = Context::standalone();
        let version = disk.freeze_history(&doc, None, 2 << 20, &ctx).unwrap();
        let bytes = lock(&disk.buffers.0).as_ref().unwrap().1.reserved();
        assert!((1..=(512 << 10)).contains(&bytes));
        let stored = disk.used_bytes();
        assert!(disk.buffer_expiry().is_some());
        disk.release_buffers();
        assert!(disk.buffer_expiry().is_none());
        assert_eq!(disk.used_bytes(), stored);
        drop(doc);
        let snapshot = version.thaw_with_limit(&ctx, 2 << 20).unwrap();
        assert_eq!(snapshot.current_plane().pixel(2, 0), [1, 2, !2, 15]);
        lock(&disk.buffers.0).as_mut().unwrap().0 -= IDLE;
        assert_eq!(disk.buffer_expiry(), Some(Duration::ZERO));
        disk.expire_history(false);
        assert!(disk.buffer_expiry().is_none());
        drop(snapshot);
        let weak = Arc::downgrade(&disk.buffers);
        drop(disk);
        assert!(weak.upgrade().is_none());
        let restored = version.thaw_with_limit(&ctx, 2 << 20).unwrap();
        assert_eq!(restored.current_plane().pixel(1, 0), [1, 1, !1, 15]);
    }
}
