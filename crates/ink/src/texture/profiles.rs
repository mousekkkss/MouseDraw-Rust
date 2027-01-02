//! Bounded reuse of large imported tips between strokes. Ownership of
//! the selected response stays with the source, never the registry.
use super::{Arc, Level, Mutex, Prepared, Response, Texture, Weak};
use std::collections::VecDeque;
use std::mem::size_of;

const LIMIT: usize = 12 * 1024 * 1024;
static LARGE: Registry = Registry::new(LIMIT);

struct Reservation {
    owner: Weak<Prepared>,
    bytes: usize,
}

struct Registry {
    limit: usize,
    entries: Mutex<VecDeque<Reservation>>,
}

/// Reserve for *all* potential reductions and the mapped A16 plane, even
/// when only one of them is initially requested. Later zooming in must
/// never silently exceed the retained-image budget. Full RGB is borrowed
/// from the source. A reduced level holds its own alpha-weighted colors.
fn charge(source: &Texture, profile: &Response) -> usize {
    let mut bytes = source.coverage().len() * size_of::<u16>();
    let step = if source.rgb().is_some() { 8 } else { 2 };
    let (mut w, mut h) = (source.width, source.height);
    while w > 1 || h > 1 {
        w = w.div_ceil(2);
        h = h.div_ceil(2);
        bytes += (w * h) as usize * step;
    }
    // The longest supported pyramid has 12 reductions. Its Vec grows
    // to 16 entries. Include the curve and the Arc's two counters.
    // A deferred first level still reserves its slot and all of its pixels.
    bytes += 16 * size_of::<Level>() + size_of::<Response>() + 2 * size_of::<usize>()
        + size_of::<std::sync::OnceLock<Level>>();
    bytes.saturating_add(profile.curve.0.capacity().saturating_mul(size_of::<[f32; 2]>()))
}

impl Registry {
    const fn new(limit: usize) -> Self {
        Self { limit, entries: Mutex::new(VecDeque::new()) }
    }

    fn publish(&self, source: &Texture, profile: &Arc<Response>) {
        let bytes = charge(source, profile);
        if bytes > self.limit { return; }
        let owner = Arc::downgrade(&source.prepared);
        // Drop retired pixel buffers only after releasing the bookkeeping
        // locks. The UI checks the per-source slot with try_lock and never
        // acquires this registry. No new work is started while holding it.
        let mut retired = Vec::new();
        let mut entries = self.entries.lock().unwrap_or_else(|p| p.into_inner());
        let Ok(mut target) = source.prepared.last.try_lock() else { return; };
        entries.retain(|entry| entry.owner.strong_count() != 0);
        let other = |entry: &Reservation| !owner.ptr_eq(&entry.owner);
        let mut used: usize = entries.iter().filter(|e| other(e)).map(|e| e.bytes).sum();
        while used > self.limit - bytes {
            let Some(index) = entries.iter().position(other) else { return; };
            let victim = &entries[index];
            if let Some(held) = victim.owner.upgrade() {
                // A contended slot simply means this result is not cached.
                // Existing active strokes own their independent response Arc.
                let Ok(mut slot) = held.last.try_lock() else { return; };
                if let Some(old) = slot.take() { retired.push(old); }
            }
            used -= victim.bytes;
            entries.remove(index);
        }
        entries.retain(other);
        if let Some(old) = target.replace(profile.clone()) { retired.push(old); }
        entries.push_back(Reservation { owner, bytes });
    }
}

pub(super) fn retain(source: &Texture, profile: &Arc<Response>) {
    #[cfg(test)]
    if TEST_POOL.with(|slot| {
        let pool = slot.borrow();
        let Some(pool) = pool.as_ref() else { return false; };
        if pool.limit != 0 { pool.publish(source, profile); }
        true
    }) { return; }
    LARGE.publish(source, profile);
}

#[cfg(test)]
thread_local! {
    static TEST_POOL: std::cell::RefCell<Option<Registry>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
mod tests;
