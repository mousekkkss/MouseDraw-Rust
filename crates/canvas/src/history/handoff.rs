//! An allocator may have several MiB free in other worker arenas and
//! still refuse the first contiguous request on the input thread after
//! a successful retry. Keep a short address window for that hand-off.
//! Only a real whole-stroke recovery on the raster worker opts in.
use super::{Depth, Live, tiles};
use memmap2::MmapMut;

// Room for the next decoded RGBA16 tile, its source, and the owner's
// directory work. The reservation has no pixel data and no page is
// touched. Never turn the absence of this optional window into refusal.
#[inline]
pub(super) fn hold(live: &Live, depth: Depth) -> Option<MmapMut> {
    if live.raster_only && live.retry && live.wide && depth == Depth::Sixteen {
        reserve(|bytes| MmapMut::map_anon(bytes).ok())
    } else {
        None
    }
}

#[cold]
fn reserve<T>(mut request: impl FnMut(usize) -> Option<T>) -> Option<T> {
    let guard = [3, 2, 1].into_iter().find_map(|count| request(count * tiles::BYTES));
    #[cfg(feature = "heap-trace")]
    if guard.is_some() {
        use std::io::Write;
        let _ = writeln!(std::io::stderr().lock(), "lean_step handoff reserved");
    }
    guard
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Document, Editor, history::StrokeSpec};
    use mousedraw_ink::{Brush, Tool};

    #[test]
    fn handoff_window_is_optional_and_only_held_by_a_recovering_worker() {
        let mut calls = [0; 3];
        let mut i = 0;
        assert_eq!(reserve(|bytes| {
            calls[i] = bytes;
            i += 1;
            None::<usize>
        }), None);
        assert_eq!(calls, [3 * tiles::BYTES, 2 * tiles::BYTES, tiles::BYTES]);
        assert_eq!(reserve(|bytes| (bytes <= 2 * tiles::BYTES).then_some(bytes)), Some(calls[1]));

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
}
