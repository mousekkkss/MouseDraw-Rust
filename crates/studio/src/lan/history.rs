//! In collaboration one person's undo is a new, guarded operation.
//! A stored whole-document snapshot could silently erase another user's work.
use mousedraw_canvas::Document;
use mousedraw_coop::canonical_view;
use mousedraw_delta as delta;
use std::collections::VecDeque;

#[derive(Default)]
pub(super) struct History {
    back: VecDeque<Vec<u8>>,
    forward: VecDeque<Vec<u8>>,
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
            delta::diff(&after, &before, budget)?.encode(budget)
        })();
        if let Ok(data) = computed {
            for redo in self.forward.drain(..) {
                self.bytes -= redo.len();
            }
            self.bytes += data.len();
            self.back.push_back(data);
            while self.back.len() > 128 || (self.bytes > budget / 3 && self.back.len() > 1) {
                self.bytes -= self.back.pop_front().unwrap().len();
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
    ) -> Result<(Document, Vec<u8>), String> {
        let (stack, destination) = if redo {
            (&self.forward, &mut self.back)
        } else {
            (&self.back, &mut self.forward)
        };
        let encoded = stack.back().ok_or("本次协作中没有可回退的本机操作")?;
        destination.try_reserve(1).map_err(|_| "协作历史内存不足，画面保持不变")?;
        let patch = delta::Delta::decode(encoded, budget)?;
        let base = canonical_view(current)?;
        let mut next = delta::merge(&base, &patch, budget)
            .map_err(|_| "其他设备已改动相同内容，本次未撤销，当前画面保持不变")?;
        let reversed = delta::diff(canonical_view(&next)?.as_ref(), &base, budget)?.encode(budget)?;
        if let Some(l) = next.layer(current.active) {
            let mask = l.mask.is_some() && current.edit_mask;
            next.active = current.active;
            next.edit_mask = mask;
        }
        Ok((next, reversed))
    }
    pub(super) fn applied(&mut self, redo: bool, reversed: Vec<u8>) {
        let (src, dst) = if redo {
            (&mut self.forward, &mut self.back)
        } else {
            (&mut self.back, &mut self.forward)
        };
        if let Some(prev) = src.pop_back() {
            self.bytes -= prev.len();
            self.bytes += reversed.len();
            dst.push_back(reversed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mousedraw_canvas::Depth;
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
}
