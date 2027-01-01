//! An allocator may have several MiB free in other worker arenas and
//! still refuse the first contiguous request on the input thread after
//! a successful retry. A constrained input owner can keep one small
//! window across worker replacement. Otherwise reserve only at recovery.
use super::{Depth, Editor, Live, tiles};
use memmap2::MmapMut;

/// Optional address space owned by one active contact, never by its
/// queued packets or disposable editors. No pages are read or written.
#[doc(hidden)]
pub struct HandoffWindow {
    _mapping: MmapMut,
}

impl Editor {
    /// Called by a constrained serial producer at first submission or a
    /// partitioned producer on a subsequent system trim.
    /// The producer may replace both editors before the terminal reply.
    #[doc(hidden)]
    pub fn reserve_raster_handoff(&self) -> Option<HandoffWindow> {
        let live = self.live.as_ref()?;
        if self.doc.depth != Depth::Sixteen || !live.wide || live.raster_only || live.retry {
            return None;
        }
        reserve(2, |bytes| MmapMut::map_anon(bytes).ok())
            .map(|_mapping| HandoffWindow { _mapping })
    }

    /// A replay has an existing window on its producer. This is only
    /// a hint to skip a second reservation, never a dependency on it.
    #[doc(hidden)]
    pub fn use_owner_handoff(&mut self) {
        if let Some(live) = &mut self.live
            && live.raster_only && live.retry
        {
            live.owner_handoff = true;
        }
    }
}

// Room for the next decoded RGBA16 tile, its source, and the owner's
// directory work. The reservation has no pixel data and no page is
// touched. Never turn the absence of this optional window into refusal.
#[inline]
pub(super) fn hold(live: &Live, depth: Depth) -> Option<MmapMut> {
    if live.raster_only && live.retry && !live.owner_handoff && live.wide && depth == Depth::Sixteen {
        reserve(3, |bytes| MmapMut::map_anon(bytes).ok())
    } else {
        None
    }
}

#[cold]
fn reserve<T>(limit: usize, mut request: impl FnMut(usize) -> Option<T>) -> Option<T> {
    (1..=limit).rev().find_map(|count| {
        let bytes = count * tiles::BYTES;
        let guard = request(bytes)?;
        #[cfg(feature = "heap-trace")]
        {
            use std::io::Write;
            let _ = writeln!(std::io::stderr().lock(),
                "lean_step handoff reserved bytes={bytes} early={}", limit == 2);
        }
        Some(guard)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Document, history::StrokeSpec};
    use mousedraw_ink::{Brush, Tool};

    #[test]
    fn handoff_window_is_optional_and_only_held_by_a_recovering_worker() {
        let mut calls = [0; 3];
        let mut i = 0;
        assert_eq!(reserve(3, |bytes| {
            calls[i] = bytes;
            i += 1;
            None::<usize>
        }), None);
        assert_eq!(calls, [3 * tiles::BYTES, 2 * tiles::BYTES, tiles::BYTES]);
        assert_eq!(reserve(3, |bytes| (bytes <= 2 * tiles::BYTES).then_some(bytes)), Some(calls[1]));

        let mut editor = Editor::new(Document::new(131, 128, Depth::Sixteen).unwrap());
        for size in [32., 1024.] {
            let mut brush = Brush::studio_default(Tool::Brush);
            brush.size = size;
            assert!(editor.begin(StrokeSpec {
                brush, tool: Tool::Brush, seed: 8, color: [20, 32, 12, 65535],
            }));
            editor.pack_large_on_release();
            assert!(hold(editor.live.as_ref().unwrap(), Depth::Sixteen).is_none());
            editor.publish_raster_only();
            assert!(hold(editor.live.as_ref().unwrap(), Depth::Sixteen).is_none());
            editor.recover_on_release();
            let live = editor.live.as_ref().unwrap();
            assert!(hold(live, Depth::Eight).is_none());
            let window = hold(live, Depth::Sixteen);
            assert_eq!(window.is_some(), size >= 1024.);
            if let Some(map) = window { assert_eq!(map.len(), calls[0]); }
            assert!(!editor.stroke_refused());
            editor.cancel();
        }
    }

    #[test]
    fn early_handoff_is_bounded_and_excludes_a_second_recovery_window() {
        let mut sizes = Vec::new();
        assert_eq!(reserve(2, |n| { sizes.push(n); None::<usize> }), None);
        assert_eq!(sizes, [2 * tiles::BYTES, tiles::BYTES]);
        assert_eq!(reserve(2, |n| (n == tiles::BYTES).then_some(n)), Some(tiles::BYTES));

        for (depth, size, eligible) in [
            (Depth::Eight, 1024., false), (Depth::Sixteen, 1023., false),
            (Depth::Sixteen, 1024., true),
        ] {
            let mut owner = Editor::new(Document::new(131, 128, depth).unwrap());
            let mut brush = Brush::studio_default(Tool::Brush);
            brush.size = size;
            let spec = StrokeSpec { brush, tool: Tool::Brush, seed: 8, color: [20, 32, 12, 65535] };
            assert!(owner.reserve_raster_handoff().is_none());
            assert!(owner.begin(spec.clone()));
            let window = owner.reserve_raster_handoff();
            assert_eq!(window.is_some(), eligible);
            let Some(window) = window else { continue; };
            assert_eq!(window._mapping.len(), 2 * tiles::BYTES);
            let mut pending = Some(window);
            let mut worker = Editor::new(owner.raster_source());
            owner.cancel();
            for existing in [true, false] {
                if !existing { drop(pending.take()); }
                assert!(worker.begin(spec.clone()));
                worker.publish_raster_only();
                worker.recover_on_release();
                if existing { worker.use_owner_handoff(); }
                assert!(worker.reserve_raster_handoff().is_none());
                let fallback = hold(worker.live.as_ref().unwrap(), depth);
                assert_eq!(fallback.is_some(), !existing);
                assert!(!worker.stroke_refused());
                worker.cancel();
            }
        }
    }
}
