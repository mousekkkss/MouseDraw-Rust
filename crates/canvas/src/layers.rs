use crate::{Blend, Editor, Layer, Tile, flatten_tile};
use std::sync::Arc;

impl Editor {
    pub fn duplicate_layer(&mut self) -> Result<(), String> {
        self.edit("复制图层", |d| {
            let root = d.active;
            let mut copies: Vec<_> = d
                .layers
                .iter()
                .filter(|l| l.id == root || d.inside(l.id, root))
                .cloned()
                .collect();
            if d.layers.len() + copies.len() > crate::MAX_LAYERS {
                return Err("图层数量达到上限".into());
            }
            let ids: Vec<_> = (d.next_id()..=u64::MAX)
                .chain(1..d.next_id())
                .filter(|&id| d.layer(id).is_none())
                .take(copies.len())
                .collect();
            let remap: std::collections::BTreeMap<_, _> =
                copies.iter().map(|p| p.id).zip(ids).collect();
            for (&old,&new) in &remap {
                crate::effect::duplicate(d,old,new)?;
                crate::vector_mask::duplicate(d,old,new);
            }
            for l in &mut copies {
                if l.id == root {
                    l.name = format!("{} 副本", l.name);
                    l.locked = false;
                }
                l.id = remap[&l.id];
                if let Some(p) = l.parent.and_then(|id| remap.get(&id).copied()) {
                    l.parent = Some(p);
                }
            }
            let index = d.active_index().unwrap() + 1;
            d.layers.splice(index..index, copies);
            d.active = remap[&root];
            d.canonicalize()
        })
    }
    pub fn remove_layer(&mut self) -> Result<(), String> {
        self.edit("删除图层", |d| {
            if d.layers.len() == 1 {
                return Err("至少保留一个可编辑图层".into());
            }
            if d.active_layer().locked {
                return Err("图层已锁定".into());
            }
            let removal: std::collections::BTreeSet<_> = d
                .layers
                .iter()
                .filter(|l| l.id == d.active || d.inside(l.id, d.active))
                .map(|l| l.id)
                .collect();
            if removal.len() == d.layers.len() {
                return Err("至少保留一个图层".into());
            }
            if d.layers.iter().any(|l| removal.contains(&l.id) && l.locked) {
                return Err("组内含有锁定图层".into());
            }
            let i = d
                .layers
                .iter()
                .position(|l| removal.contains(&l.id))
                .unwrap();
            let parent = d.active_layer().parent;
            d.layers.retain(|l| !removal.contains(&l.id));
            d.active = d.layers[i.saturating_sub(1)].id;
            if let Some(first) = d.layers.iter_mut().find(|l| l.parent == parent) {
                first.clip = false;
            }
            d.canonicalize()
        })
    }
    pub fn move_layer(&mut self, delta: i32) -> Result<(), String> {
        self.edit("排列图层", |d| {
            let i = d.active_index().unwrap();
            let siblings: Vec<_> = d
                .layers
                .iter()
                .enumerate()
                .filter(|(_, l)| l.parent == d.active_layer().parent)
                .map(|(i, _)| i)
                .collect();
            let current = siblings.iter().position(|&a| a == i).unwrap();
            let target = siblings
                [(current as i64 + i64::from(delta)).clamp(0, siblings.len() as i64 - 1) as usize];
            if i == target {
                return Err("图层已在边界".into());
            }
            if d.active_layer().locked || d.active_layer().lock_position {
                return Err("图层已锁定".into());
            }
            let layer = d.layers.remove(i);
            let parent = layer.parent;
            d.layers.insert(target, layer);
            if d.layers
                .iter()
                .find(|l| l.parent == parent)
                .is_some_and(|l| l.clip)
            {
                return Err("最下层不能是剪贴层，请先释放剪贴".into());
            }
            d.canonicalize()
        })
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
