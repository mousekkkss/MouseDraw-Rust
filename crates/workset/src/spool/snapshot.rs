//! Neighbouring plane edits can use one verified, pixel-free layer
//! directory. Never infer that two public Documents have equal metadata.
use super::*;
use mousedraw_canvas::history::ColdSnapshot;

#[cfg(test)]
pub(super) mod tests;

const KEEP: &str = "暂存工作内存不足，已保留原有历史记录";

// An empty active layer can still be the first snapshot of a very
// large file. Before a previous directory exists, *all* these pages
// must pass capture, compression and readback. Count roots only, without
// reading pixels. The scheduler still guards input, heat and GPU traffic.
pub(super) fn large_initial_write(mut counts: impl Iterator<Item = usize>) -> bool {
    let mut remaining = 2048usize;
    counts.any(|n| {
        remaining = remaining.saturating_sub(n);
        remaining == 0
    })
}

// A moderate old plane can be visited after thousands of verified
// blocks. After a trim the only codec slot may hold a shorter encoded
// payload. Reserve one *uninitialized* capture page before the first
// proof fragments the heap. This is independent of spill pacing.
pub(super) fn anticipate_capture(active: usize, archived: usize) -> bool {
    active >= 512 || active >= 128 && archived >= 1024
}

impl FrozenDocument {
    /// An expired identity keeps neither the directory's layer buffers
    /// nor the originals alive. Weak identities cannot match an allocation
    /// made later at a recycled address.
    pub fn matches_directory(&self, next: &ColdSnapshot) -> bool {
        next.plane_parts().is_some_and(|(base, _)| {
            Weak::ptr_eq(&self.0.source, &Arc::downgrade(base))
        })
    }
}

impl Spool {
    /// Commit an immutable history entry on a storage worker. A failed
    /// reservation leaves the editor's original entry authoritative.
    pub fn freeze_snapshot(&self, snapshot: ColdSnapshot, prior: Option<&FrozenDocument>,
        limit: usize, context: &Context) -> Result<FrozenDocument, String>
    {
        #[cfg(feature = "heap-trace")]
        let _timing = spill_time::start(&snapshot);
        context.checkpoint()?;
        // Only an actual stroke's old plane can unblock the next large
        // writer as soon as verification completes. Directory backups,
        // full document snapshots and smaller edits keep ordinary pacing.
        let active_pages = snapshot.plane_parts().map_or(0, |(_, plane)| plane.len());
        let source = snapshot.plane_parts().map_or_else(Weak::new, |(base, _)| Arc::downgrade(base));
        if let Some((base, active)) = snapshot.plane_parts()
            && let Some(same) = prior.filter(|f| f.matches_directory(&snapshot))
        {
            // The original validation covered this very directory. The
            // active plane is the only mutable slot relative to that proof.
            // Validate all roots again, including the replacement's bounds.
            base.validate()?;
            if !active.within(base.width.div_ceil(EDGE), base.height.div_ceil(EDGE)) {
                return Err("工程含越界图块".into());
            }
            let slot = base.current_plane();
            let roots = planes(base).map(|plane| {
                if std::ptr::eq(plane, slot) { active } else { plane }
            });
            let selection = base.selection.as_ref();
            let charge = Self::history_charge(roots.clone(), selection, limit)?;
            let mut handles = Vec::new();
            handles.try_reserve_exact(charge.2.len()).map_err(|_| KEEP)?;
            handles.extend(roots.cloned());
            let previous = Previous {
                frozen: prior, recent: self.recent.find_active(active), sibling: false, source, active_pages,
            };
            let hints = underlay::Hints::for_plane(base, active);
            // Reuse only the stripped metadata. Validate and write every
            // changed root, alias and selection by the normal path.
            writer_note!("shared_directory", "layers={} roots={}", base.layers.len(), handles.len());
            return self.commit_history(same.0.metadata.clone(), &handles, selection, hints,
                previous, Some(charge), context);
        }

        let doc = snapshot.try_into_document().ok_or(KEEP)?;
        if !Self::fits_history(&doc, limit) {
            return Err("恢复所需空间超过工作内存上限，已保留内存原件".into());
        }
        let recent = self.recent.find(&doc);
        self.freeze_one(Cow::Owned(doc), Previous {
            frozen: prior, recent, sibling: false, source, active_pages,
        }, limit, context)
    }
}
