//! In collaboration one person's undo is a new, guarded operation.
//! A stored whole-document snapshot could silently erase another user's work.
use mousedraw_canvas::Document;
use mousedraw_coop::canonical_view;
use mousedraw_delta::HistoryPatch;
use std::collections::VecDeque;

#[derive(Default)]
pub(super) struct History {
    back: VecDeque<HistoryPatch>,
    forward: VecDeque<HistoryPatch>,
    bytes: usize,
}

impl History {
    pub(super) fn counts(&self) -> [usize; 2] {
        [self.back.len(), self.forward.len()]
    }
    pub(super) fn record(
        &mut self,
        before: &Document,
        after: &Document,
        budget: usize,
    ) -> Result<(), String> {
        let computed = (|| {
            self.back.try_reserve(1).map_err(|_| "协作历史内存不足")?;
            let after = canonical_view(after)?;
            let before = canonical_view(before)?;
            HistoryPatch::new(&after, &before, budget)
        })();
        if let Ok(data) = computed {
            for redo in self.forward.drain(..) {
                self.bytes -= redo.bytes();
            }
            self.bytes += data.bytes();
            self.back.push_back(data);
            while self.back.len() > 128 || (self.bytes > budget / 3 && self.back.len() > 1) {
                self.bytes -= self.back.pop_front().unwrap().bytes();
            }
            Ok(())
        } else {
            *self = Self::default();
            Err("本次更改已保存到协作队列，但过大，无法在协作中撤销".into())
        }
    }
    pub(super) fn target(
        &mut self,
        current: &Document,
        redo: bool,
        budget: usize,
    ) -> Result<(Document, HistoryPatch), String> {
        let (stack, destination) = if redo {
            (&self.forward, &mut self.back)
        } else {
            (&self.back, &mut self.forward)
        };
        let patch = stack.back().ok_or("本次协作中没有可回退的本机操作")?;
        destination.try_reserve(1).map_err(|_| "协作历史内存不足，画面保持不变")?;
        let base = canonical_view(current)?;
        let mut next = patch.merge(&base, budget)
            .map_err(|_| "其他设备已改动相同内容，本次未撤销，当前画面保持不变")?;
        let reversed = HistoryPatch::new(canonical_view(&next)?.as_ref(), &base, budget)?;
        if let Some(l) = next.layer(current.active) {
            let mask = l.mask.is_some() && current.edit_mask;
            next.active = current.active;
            next.edit_mask = mask;
        }
        Ok((next, reversed))
    }
    pub(super) fn applied(&mut self, redo: bool, reversed: HistoryPatch) {
        let (src, dst) = if redo {
            (&mut self.forward, &mut self.back)
        } else {
            (&mut self.back, &mut self.forward)
        };
        if let Some(prev) = src.pop_back() {
            self.bytes -= prev.bytes();
            self.bytes += reversed.bytes();
            dst.push_back(reversed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mousedraw_canvas::Depth;
    use mousedraw_delta as delta;
    const MAX: usize = 8 << 20;
    #[test]
    fn undo_then_redo_only_my_pixels_and_refuse_overlapping_newer_edits() {
        let mut history = History::default();
        let original = Document::new(32, 32, Depth::Sixteen).unwrap();
        let mut mine = original.clone();
        mine.active_mut().pixels.row_mut(2, 3, 32)[0] = [3; 4];
        history.record(&original, &mine, MAX).unwrap();
        let mut both = mine.clone();
        both.active_mut().pixels.row_mut(3, 3, 32)[0] = [4; 4];
        let (reverted, inverse) = history.target(&both, false, MAX).unwrap();
        history.applied(false, inverse);
        assert_eq!(reverted.active_layer().pixels.pixel(2, 3), [0; 4]);
        assert_eq!(reverted.active_layer().pixels.pixel(3, 3), [4; 4]);
        let (mut again, forward) = history.target(&reverted, true, MAX).unwrap();
        history.applied(true, forward);
        assert_eq!(
            delta::digest(&again).unwrap(),
            delta::digest(&both).unwrap()
        );
        again.active_mut().pixels.row_mut(2, 3, 32)[0] = [7; 4];
        assert!(history.target(&again, false, MAX).is_err());
        assert_eq!(history.counts(), [1, 0]);
    }

    #[test]
    fn undo_and_redo_of_mask_clear_preserve_newer_peer_ink_and_both_stacks() {
        use mousedraw_canvas::{Editor, Tiles};
        let mut editor = Editor::new(Document::new(257, 129, Depth::Sixteen).unwrap());
        editor.add_layer().unwrap();
        editor.add_mask(true).unwrap();
        let white = editor.doc().clone();
        assert!(white.edit_mask && white.active_layer().mask_default == u16::MAX);
        editor.clear_layer().unwrap();
        let black = editor.doc().clone();
        assert!(black.edit_mask && black.active_layer().mask_default == 0);
        let mut history = History::default();
        history.record(&white, &black, MAX).unwrap();
        let mark = |doc: &mut Document| {
            let fill = [0, 0, 0, doc.active_layer().mask_default];
            let mask = doc.active_mut().mask.as_mut().unwrap();
            mask.row_mut_with(130, 5, 257, fill)[0] = [1, 2, 3, 12345];
        };
        let mut peer = black.clone();
        mark(&mut peer);
        let before = delta::digest(&peer).unwrap();
        let charge = history.bytes;
        for _ in 0..2 {
            assert!(history.target(&peer, false, MAX).is_err());
            assert_eq!(history.counts(), [1, 0]);
            assert_eq!(history.bytes, charge);
            assert_eq!(delta::digest(&peer).unwrap(), before);
        }

        // Restoring just that mask unblocks the same undo, even if the
        // other device has drawn on another layer and its own mask.
        peer.active_mut().mask = Some(Tiles::default());
        peer.layers[0].pixels.row_mut(251, 13, 257)[0] = [9, 11, 17, 0];
        peer.layers[0].mask = Some(Tiles::default());
        peer.layers[0].mask.as_mut().unwrap().row_mut(2, 1, 257)[0][3] = 23456;
        let (mut undone, inverse) = history.target(&peer, false, MAX).unwrap();
        history.applied(false, inverse);
        let mut expected = peer.clone();
        expected.active_mut().mask_default = u16::MAX;
        assert_eq!(delta::digest(&undone).unwrap(), delta::digest(&expected).unwrap());
        assert!(undone.edit_mask && undone.active == white.active);
        mark(&mut undone);
        assert!(history.target(&undone, true, MAX).is_err());
        assert_eq!(history.counts(), [0, 1]);
        let (redone, forward) = history.target(&expected, true, MAX).unwrap();
        history.applied(true, forward);
        assert_eq!(delta::digest(&redone).unwrap(), delta::digest(&peer).unwrap());
        assert_eq!(history.counts(), [1, 0]);
    }

    #[test]
    fn independent_mask_pages_survive_shared_undo_and_redo() {
        let mut editor = mousedraw_canvas::Editor::new(
            Document::new(512, 96, Depth::Sixteen).unwrap(),
        );
        editor.add_mask(true).unwrap();
        let mut baseline = editor.doc().clone();
        let mark = |doc: &mut Document, x, amount| {
            let mask = doc.active_mut().mask.as_mut().unwrap();
            mask.row_mut_with(x, 8, 512, [0, 0, 0, u16::MAX])[0][3] = amount;
        };
        let mut mine = baseline.clone();
        mark(&mut mine, 3, 781);
        let mut history = History::default();
        history.record(&baseline, &mine, MAX).unwrap();
        mark(&mut mine, 271, 10907);
        mark(&mut baseline, 271, 10907);
        let (undo, inverse) = history.target(&mine, false, MAX).unwrap();
        history.applied(false, inverse);
        assert_eq!(delta::digest(&undo).unwrap(), delta::digest(&baseline).unwrap());
        let (redo, _) = history.target(&undo, true, MAX).unwrap();
        assert_eq!(delta::digest(&redo).unwrap(), delta::digest(&mine).unwrap());
    }
}
