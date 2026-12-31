//! A steady working set for small machines, independent of temporary OS
//! pressure. None of these targets is persisted or used to reject an edit.
use super::{MIB, Resources};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Device {
    parallel_mib: usize,
    lanes: usize,
    pub(super) atlas_mib: u32,
    pub(super) history_mib: usize,
}

impl Device {
    fn for_memory(total_mib: u32) -> Option<Self> {
        // Keep room for the foreground document, raster workers, display
        // and OS. CPU and graphics allocations may share physical memory.
        let (parallel_mib, lanes, atlas_mib, history_mib) = match total_mib {
            1..=512 => (48, 1, 16, 12),
            513..=1024 => (96, 1, 24, 20),
            1025..=2048 => (160, 1, 32, 36),
            2049..=3072 => (256, 2, 48, 56),
            3073..=4096 => (384, 2, 64, 72),
            _ => return None,
        };
        Some(Self {
            parallel_mib,
            lanes,
            atlas_mib,
            history_mib,
        })
    }
}

impl Resources {
    pub(crate) fn observe_capacity(&mut self, total_mib: u32) {
        // Missing telemetry should never enlarge the cache again.
        if total_mib == 0 {
            return;
        }
        let next = Device::for_memory(total_mib);
        if self.device == next {
            return;
        }
        let previous = self.active_budget(false);
        self.device = next;
        self.trim_gpu |= self.active_budget(false) < previous;
        if let Ok(pool) = &self.pool {
            pool.set_parallel_limits(next.map(|d| (d.parallel_mib * MIB, d.lanes)));
        }
    }

    pub(crate) fn compact(&self) -> bool {
        self.device.is_some()
    }

    /// Threshold for moving older history to verified scratch storage.
    /// With scratch disabled, the previous resident undo policy still applies.
    pub(super) fn hot_history(&self, user: usize, low: bool) -> usize {
        let limit = self.limits.bytes();
        // With no disk a transient pressure signal must not become a
        // smaller hard limit: Editor::trim cannot recover those steps
        // when RAM is available again. Keep the normal user/byte limits.
        let hot = user.min(if low && self.limits.scratch != 0 {
            (limit / 4).min(64 * MIB)
        } else {
            limit / 2
        });
        if self.limits.scratch != 0
            && let Some(device) = self.device
        {
            return hot.min(device.history_mib * MIB);
        }
        hot
    }
}
