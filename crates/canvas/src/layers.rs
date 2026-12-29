use crate::{Blend, Editor, Layer, Tile, flatten_tile};
use std::sync::Arc;

mod set;
impl Editor {
    pub fn duplicate_layer(&mut self) -> Result<(), String> {
        self.duplicate_layers(&[self.doc().active]).map(|_|())
    }
    pub fn remove_layer(&mut self) -> Result<(), String> {
        self.remove_layers(&[self.doc().active])
    }
    pub fn move_layer(&mut self, delta: i32) -> Result<(), String> {
        self.move_layers(&[self.doc().active],delta)
    }
    pub fn merge_down(&mut self) -> Result<(), String> {
        self.edit("向下合并", |d| {
            let i = d.active_index().unwrap();
            if i == 0 {
                return Err("已经是最下层".into());
            }
            let (below, above) = (&d.layers[i - 1], &d.layers[i]);
            if below.parent != above.parent || below.group || above.group {
                return Err("请先合并图层组，再合并同级图层".into());
            }
            if !above.visible || !below.visible || above.locked || below.locked {
                return Err("请先显示并解锁两个图层".into());
            }
            if below.clip
                || d.layers.get(i + 1).is_some_and(|l| l.clip)
                || (i > 1 && (below.blend != Blend::Normal || above.blend != Blend::Normal))
            {
                return Err("合并会改变下层混合或剪贴外观，请先处理关联图层".into());
            }
            let mut merged = Layer::empty(below.id, below.name.clone());
            merged.parent = below.parent;
            let mut pair = d.clone();
            pair.layers = vec![below.clone(), above.clone()];
            for l in &mut pair.layers {
                l.parent = None;
            }
            for key in pair.content_coords() {
                let pixels = flatten_tile(&pair, key, false);
                let tile = Tile::from_pixels(pixels).unwrap();
                if !tile.is_empty() {
                    merged.pixels.set(key, Some(Arc::new(tile)));
                }
            }
            d.layers.remove(i);
            d.active = merged.id;
            d.layers[i - 1] = merged;
            Ok(())
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Depth, Document, sample};
    #[test]
    fn merging_is_reversible_and_keeps_edge_pixels() {
        let mut d = Document::new(257, 4097, Depth::Sixteen).unwrap();
        d.active_mut().pixels.row_mut(256, 4096, 257)[0] = [245, 19, 35000, 20001];
        let mut e = Editor::new(d);
        e.duplicate_layer().unwrap();
        assert!(e.doc().layers[0].pixels.same(&e.doc().layers[1].pixels));
        let result = sample(e.doc(), 256, 4096, false);
        e.merge_down().unwrap();
        assert_eq!(sample(e.doc(), 256, 4096, false), result);
        assert_eq!(e.doc().layers.len(), 1);
        e.undo();
        e.move_layer(-1).unwrap();
        assert_eq!(e.doc().layers[0].id, 2);
        e.remove_layer().unwrap();
        assert_eq!(e.doc().active, 1);
        assert!(e.remove_layer().is_err());
    }
}
