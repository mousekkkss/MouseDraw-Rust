//! A validation transaction never sees more than MAX_LAYERS entries.
//! Resolve against the immutable layer slice, so neither a second tree of
//! references nor a scan per old layer is needed to price a history entry.
use crate::{Layer, LayerId, MAX_LAYERS};

const SLOTS: usize = (MAX_LAYERS * 2).next_power_of_two();
const _: () = assert!(MAX_LAYERS < u16::MAX as usize && SLOTS <= 2048);

pub(crate) struct Index([u16; SLOTS]);

impl Index {
    pub(crate) fn new() -> Self { Self([0; SLOTS]) }

    #[inline]
    fn bucket(id: LayerId) -> usize {
        (id.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> (64 - SLOTS.ilog2())) as usize
    }

    // Slots store position + 1. Equal buckets are never equivalent IDs.
    // At most half the slots are occupied, even for a full document.
    #[inline]
    fn slot(&self, layers: &[Layer], id: LayerId) -> usize {
        let mut i = Self::bucket(id);
        loop {
            let v = self.0[i];
            if v == 0 || layers[v as usize - 1].id == id { return i; }
            i = (i + 1) & (SLOTS - 1);
        }
    }

    pub(crate) fn insert(&mut self, layers: &[Layer], pos: usize) -> bool {
        assert!(layers.len() <= MAX_LAYERS);
        let i = self.slot(layers, layers[pos].id);
        if self.0[i] != 0 { return false; }
        self.0[i] = (pos + 1) as u16;
        true
    }

    #[inline]
    pub(crate) fn find<'a>(&self, layers: &'a [Layer], id: LayerId) -> Option<&'a Layer> {
        let pos = self.0[self.slot(layers, id)];
        (pos != 0).then(|| &layers[pos as usize - 1])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Document, Depth};

    #[test]
    fn collisions_wrap_and_lookup_requires_all_id_bits() {
        let mut table = Index::new();
        let mut doc = Document::new(128, 129, Depth::Sixteen).unwrap();
        // Deliberately fill the longest chain, wrapping through slot zero.
        doc.layers = (1..).filter(|&id| Index::bucket(id) == SLOTS - 1)
            .take(MAX_LAYERS).map(|id| Layer::empty(id, "")).collect();
        doc.active = doc.layers[MAX_LAYERS - 1].id;
        for i in 0..MAX_LAYERS {
            assert!(table.insert(&doc.layers, i));
            assert!(!table.insert(&doc.layers, i));
        }
        assert!(table.find(&doc.layers, 0).is_none());
        for layer in &doc.layers {
            assert!(std::ptr::eq(table.find(&doc.layers, layer.id).unwrap(), layer));
        }
        assert!(doc.validate().is_ok());
        doc.layers[0].id = doc.active;
        assert_eq!(doc.validate().unwrap_err(), "图层标识冲突");
    }

    #[test]
    fn maximum_depth_invalid_parents_and_masks_are_checked_without_allocating_a_tree() {
        let mut d = Document::new(128, 128, Depth::Sixteen).unwrap();
        d.layers = (0..65).map(|i| {
            let mut l = Layer::empty(u64::MAX - i, "");
            l.group = i < 64;
            if i != 0 { l.parent = Some(l.id + 1); }
            l
        }).collect();
        d.active = d.layers.last().unwrap().id;
        assert!(d.validate().is_ok());
        let leaf = d.active;
        d.layers[0].parent = Some(leaf);
        assert_eq!(d.validate().unwrap_err(), "图层组不存在");
        d.layers[0].parent = Some(d.layers[1].id);
        assert_eq!(d.validate().unwrap_err(), "图层组超过 64 层或存在循环");
        d.layers[0].parent = None;
        d.layers[64].group = true;
        let mut l = Layer::empty(17, "");
        l.parent = Some(leaf);
        d.layers.push(l);
        assert_eq!(d.validate().unwrap_err(), "图层组超过 64 层或存在循环");
        d.layers[65].parent = None;
        d.layers.reverse();
        d.edit_mask = true;
        assert_eq!(d.validate().unwrap_err(), "当前层没有可编辑的蒙版");
        d.active_mut().mask = Some(Default::default());
        assert!(d.validate().is_ok());
        d.active_mut().parent = Some(0);
        assert_eq!(d.validate().unwrap_err(), "图层组不存在");
    }
}
