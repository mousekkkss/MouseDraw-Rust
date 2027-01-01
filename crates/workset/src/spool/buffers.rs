//! At most one idle set of history buffers per open spool. A directory
//! can borrow the same allocation for a later thaw, but cannot keep it
//! alive. Concurrent foreground readers never wait for a writer.
use super::{Codec, Spool, Weak};
use std::{
    ops::{Deref, DerefMut},
    sync::{Mutex, atomic::{AtomicUsize, Ordering}},
    time::{Duration, Instant},
};

const IDLE: Duration = Duration::from_secs(2);

#[derive(Default)]
pub(super) struct Pool(Mutex<Option<(Instant, Codec, usize)>>, AtomicUsize);

impl Pool {
    fn epoch(&self) -> usize { self.1.load(Ordering::Acquire) }
}

pub(super) struct Workspace {
    pool: Weak<Pool>,
    value: Option<Codec>,
    epoch: usize,
}

impl Workspace {
    pub(super) fn take(pool: Weak<Pool>) -> Self {
        let mut epoch = 0;
        let previous = pool.upgrade().and_then(|p| {
            let mut slot = p.0.try_lock().ok();
            epoch = p.epoch();
            slot.as_mut()?.take()
        });
        let value = previous.filter(|(_, _, generation)| *generation == epoch)
            .map_or_else(Codec::new, |(_, value, _)| value);
        Self { pool, value: Some(value), epoch }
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
        // A trim cannot invalidate a reader mid-page. Retire its buffers
        // on return without evicting a newer writer's workspace.
        if self.epoch != pool.epoch() { return; }
        if slot.as_ref().is_some_and(|(_, idle, generation)|
            *generation == self.epoch && idle.reserved() >= bytes) { return; }
        let discard = slot.replace((Instant::now(), codec, self.epoch));
        drop(slot);
        drop(discard);
    }
}

impl Spool {
    /// No UI wake while a job has sole ownership of the buffers. Its
    /// completion already schedules the next tick.
    pub fn buffer_expiry(&self) -> Option<Duration> {
        let Ok(slot) = self.buffers.0.try_lock() else { return Some(Duration::from_millis(100)); };
        slot.as_ref().map(|(at, _, epoch)| {
            if *epoch != self.buffers.epoch() { Duration::ZERO }
            else { IDLE.saturating_sub(at.elapsed()) }
        })
    }

    pub fn release_buffers(&self) {
        // Invalidate outstanding leases even when there is no idle codec,
        // or the mutex is briefly held. A concurrent return racing this
        // notification is immediately expired, never borrowed as a hit.
        self.buffers.1.fetch_add(1, Ordering::AcqRel);
        if let Ok(mut slot) = self.buffers.0.try_lock() {
            let discard = slot.take();
            drop(slot);
            drop(discard);
        }
    }

    pub(super) fn expire_buffers(&self) {
        if let Ok(mut slot) = self.buffers.0.try_lock()
            && slot.as_ref().is_some_and(|(at, _, epoch)| *epoch != self.buffers.epoch() || at.elapsed() >= IDLE)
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
    fn pressure_retires_only_workspaces_that_were_already_borrowed() {
        let dir = tempdir().unwrap();
        let disk = Spool::new(dir.path(), 4 << 20).unwrap();
        let borrow = || super::Workspace::take(Arc::downgrade(&disk.buffers));
        let tile = Tile::from_pixels((0..PIXELS).map(|i| [i as u16, 2, 7, 0]).collect()).unwrap();
        let mut writer = borrow();
        let mut reader = borrow();
        let key = writer.pixels(&tile).unwrap();
        let header = writer.compress(key, false).unwrap();
        let bytes = writer.reserved();
        assert!(bytes > 0);
        // Both checked-out readers must still be usable after a trim.
        disk.release_buffers();
        assert!(!writer.payload(header).is_empty());
        assert_eq!(reader.pixels(&tile).unwrap(), key);
        drop(writer);
        assert_eq!(disk.buffer_expiry(), None);
        let mut next = borrow();
        assert_eq!(next.pixels(&tile).unwrap(), key);
        drop(next);
        assert!(disk.buffer_expiry().is_some());
        drop(reader);
        let leased = borrow();
        assert!(leased.reserved() > 0);
        drop(leased);
        // Force a missed try_lock. The next idle sweep must not wait 2 s.
        let held = lock(&disk.buffers.0);
        disk.release_buffers();
        drop(held);
        assert_eq!(disk.buffer_expiry(), Some(Duration::ZERO));
        disk.expire_history(false);
        assert!(disk.buffer_expiry().is_none());
        eprintln!("trimmed_workspace bytes={bytes} returned=0");
    }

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
