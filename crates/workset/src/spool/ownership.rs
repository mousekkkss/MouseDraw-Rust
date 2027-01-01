//! A verified archive may outlive the worker's Spool handle. Keep its
//! charge visible when the same scratch directory opens again, without
//! sharing page identities, recall caches or settings across writers.
use super::{Arc, AtomicU64, File, Mutex, NO_MEMORY, Ordering, Path, PathBuf, WRITE, Weak, fs, lock};

// Only a live writer or segment owns a directory. The weak registry
// cannot keep paths, temporary files or cached pages alive.
static OPEN: Mutex<Vec<Weak<Usage>>> = Mutex::new(Vec::new());

struct Usage {
    root: PathBuf,
    identity: (u64, u64),
    bytes: Mutex<u64>,
}

fn identity(root: &Path) -> Result<(u64, u64), String> {
    let meta = fs::symlink_metadata(root).map_err(|_| WRITE)?;
    if !meta.is_dir() {
        return Err("暂存位置必须是目录".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Ok((meta.dev(), meta.ino()))
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        Ok((meta.creation_time(), 0))
    }
    #[cfg(not(any(unix, windows)))]
    {
        Ok((0, 0))
    }
}

pub(super) struct Account {
    usage: Arc<Usage>,
    limit: AtomicU64,
}

impl Account {
    pub(super) fn open(root: PathBuf, limit: u64) -> Result<Self, String> {
        let id = identity(&root)?;
        let mut open = lock(&OPEN);
        open.retain(|entry| entry.strong_count() != 0);
        let current = open.iter().filter_map(Weak::upgrade)
            .find(|u| u.root == root && u.identity == id);
        let usage = match current {
            Some(owner) => owner,
            None => {
                open.try_reserve(1).map_err(|_| NO_MEMORY)?;
                let owner = Arc::new(Usage { root, identity: id, bytes: Mutex::new(0) });
                open.push(Arc::downgrade(&owner));
                owner
            }
        };
        Ok(Self { usage, limit: AtomicU64::new(limit) })
    }

    pub(super) fn create_file(&self) -> Result<File, String> {
        // A removable drive or a replaced directory can reuse a pathname.
        // Fail the pending write without touching any earlier segment.
        if identity(&self.usage.root)? != self.usage.identity {
            return Err(WRITE.into());
        }
        tempfile::tempfile_in(&self.usage.root).map_err(|_| WRITE.into())
    }

    pub(super) fn used(&self) -> u64 {
        *lock(&self.usage.bytes)
    }

    pub(super) fn limit(&self) -> u64 {
        self.limit.load(Ordering::Relaxed)
    }

    pub(super) fn set_limit(&self, limit: u64) {
        let _guard = lock(&self.usage.bytes);
        self.limit.store(limit, Ordering::Relaxed);
    }

    pub(super) fn remaining(&self) -> u64 {
        let used = lock(&self.usage.bytes);
        self.limit().saturating_sub(*used)
    }

    pub(super) fn reserve(&self, bytes: u64) -> bool {
        let mut used = lock(&self.usage.bytes);
        if bytes > self.limit().saturating_sub(*used) {
            return false;
        }
        *used += bytes;
        true
    }

    pub(super) fn release(&self, bytes: u64) {
        *lock(&self.usage.bytes) -= bytes;
    }
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use crate::codec::HEADER;
    use mousedraw_canvas::{Depth, PIXELS};
    use std::{sync::Barrier, thread};
    use tempfile::tempdir;

    const PAGE: u64 = HEADER as u64 + 8;

    fn plane(value: u16) -> Tiles {
        let page = Tile::from_pixels(vec![[value, 42, 57803, 0]; PIXELS]).unwrap();
        let mut pixels = Tiles::default();
        pixels.set([0, 0], Some(Arc::new(page)));
        pixels
    }

    #[test]
    fn adopted_receipt_remains_charged_after_the_first_writer_is_dropped() {
        let dir = tempdir().unwrap();
        let ctx = Context::standalone();
        let writer = Spool::new(dir.path(), PAGE).unwrap();
        let original = Arc::downgrade(&writer.disk);
        let mut doc = Document::new(128, 128, Depth::Sixteen).unwrap();
        doc.active_mut().pixels = plane(7);
        let ready = writer.freeze_history(&doc, None, 1 << 20, &ctx).unwrap();
        let adopted = ready.clone();
        // A tab switch drops both the task result and the first Spool.
        drop((writer, ready, doc));
        let next = Spool::new(dir.path().join("."), PAGE).unwrap();
        assert_eq!(next.used_bytes(), PAGE);
        assert_eq!(next.store(&[plane(8)], &ctx).err().as_deref(), Some(FULL));
        let previous = adopted.thaw(&ctx).unwrap();
        assert_eq!(previous.current_plane().pixel(0, 0), [7, 42, 57803, 0]);
        drop(adopted);
        assert!(original.upgrade().is_none());
        assert_eq!(next.used_bytes(), 0);
        let again = next.store(&[plane(8)], &ctx).unwrap();
        assert_eq!(again.disk_bytes(), PAGE);
    }

    fn concurrent(root: &Path, limits: [u64; 2]) -> [(Spool, Result<Archive, String>); 2] {
        let gate = &Barrier::new(2);
        thread::scope(|scope| {
            let workers = [(limits[0], 13), (limits[1], 27)].map(|(limit, value)| {
                scope.spawn(move || {
                    gate.wait();
                    let spool = Spool::new(root, limit).unwrap();
                    let result = spool.store(&[plane(value)], &Context::standalone());
                    (spool, result)
                })
            });
            workers.map(|worker| worker.join().unwrap())
        })
    }

    #[test]
    fn concurrent_first_opens_reserve_the_last_page_only_once() {
        let dir = tempdir().unwrap();
        let runs = concurrent(dir.path(), [PAGE, PAGE]);
        assert_eq!(runs.iter().filter(|(_, result)| result.is_ok()).count(), 1);
        for (spool, result) in &runs {
            assert_eq!(spool.used_bytes(), PAGE);
            if let Err(reason) = result { assert_eq!(reason, FULL); }
        }
        let observer = runs[0].0.clone();
        drop(runs);
        assert_eq!(observer.used_bytes(), 0);
    }

    #[test]
    fn different_limits_apply_independently_to_one_live_total() {
        let dir = tempdir().unwrap();
        let ctx = Context::standalone();
        let first = Spool::new(dir.path(), PAGE).unwrap();
        let prior = first.store(&[plane(1)], &ctx).unwrap();
        let [(small, denied), (large, accepted)] = concurrent(dir.path(), [PAGE, PAGE * 2]);
        assert_eq!(denied.err().as_deref(), Some(FULL));
        let accepted = accepted.unwrap();
        assert_eq!(first.used_bytes(), PAGE * 2);
        assert_eq!(small.used_bytes(), PAGE * 2);
        assert_eq!(large.used_bytes(), PAGE * 2);
        large.clone().set_limit(0);
        assert_eq!(large.limit_bytes(), 0);
        assert_eq!(small.limit_bytes(), PAGE);
        assert_eq!(first.limit_bytes(), PAGE);
        assert_eq!(accepted.restore(&ctx).unwrap()[0].pixel(0, 0)[0], 27);
        drop((prior, accepted));
        assert_eq!(small.used_bytes(), 0);
        assert!(small.store(&[plane(3)], &ctx).is_ok());
        assert_eq!(large.store(&[plane(4)], &ctx).err().as_deref(), Some(FULL));
    }

    #[test]
    fn separate_roots_never_charge_each_other_or_overwrite_a_file() {
        let dir = tempdir().unwrap();
        let left = Spool::new(dir.path().join("left"), PAGE).unwrap();
        let right = Spool::new(dir.path().join("right"), PAGE).unwrap();
        let ctx = Context::standalone();
        let _archive = left.store(&[plane(1)], &ctx).unwrap();
        assert_eq!(right.used_bytes(), 0);
        let file = dir.path().join("occupied");
        fs::write(&file, b"keep").unwrap();
        assert!(Spool::new(&file, PAGE).is_err());
        assert_eq!(fs::read(file).unwrap().as_slice(), b"keep");
        assert_eq!(left.used_bytes(), PAGE);
    }

    #[cfg(unix)]
    #[test]
    fn a_replaced_directory_cannot_receive_an_old_writers_segments() {
        let dir = tempdir().unwrap();
        let root = dir.path().join("active");
        let ctx = Context::standalone();
        let old = Spool::new(&root, PAGE * 2).unwrap();
        let prior = old.store(&[plane(7)], &ctx).unwrap();
        fs::rename(&root, dir.path().join("previous")).unwrap();
        let fresh = Spool::new(&root, PAGE).unwrap();
        assert_eq!(fresh.used_bytes(), 0);
        assert_eq!(old.store(&[plane(9)], &ctx).err().as_deref(), Some(WRITE));
        assert_eq!(prior.restore(&ctx).unwrap()[0].pixel(0, 0)[0], 7);
        assert_eq!(old.used_bytes(), PAGE);
    }
}
