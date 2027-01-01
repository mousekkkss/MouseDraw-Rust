use crate::{Blend, Document, Editor, Layer, LayerId, Selection, Tile, Tiles, mul, tiles};
mod index;
pub(crate) use index::Index;
// Stable on-disk numbers shared by project import, filters and action replay.
pub const LAYER_TAGS: &[&str] = &[
    "#d94643", "#e88130", "#ebbc3b", "#36a773", "#4288d5", "#9560bb", "#8d9296", "#27b5a2",
    "#5755c5", "#c84389", "#ef4ec1",
];
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};
impl Layer {
    /// Density-adjusted source mask before spatial feathering. Compositors
    /// should use mask_weight_at with the document extent.
    pub fn mask_weight(&self, x: u32, y: u32) -> u16 {
        if !self.mask_enabled {
            return u16::MAX;
        }
        let Some(m) = self.mask.as_ref() else {
            return u16::MAX;
        };
        let raw = m
            .tile(tiles::coord(x, y))
            .map_or(self.mask_default, |p| p.pixel(tiles::offset(x, y))[3]);
        self.mask_strength(raw)
    }
    pub fn mask_strength(&self, value: u16) -> u16 {
        !mul(!value, self.mask_density)
    }
    pub fn plane(&self, mask: bool) -> &Tiles {
        if mask {
            self.mask.as_ref().unwrap_or(&self.pixels)
        } else {
            &self.pixels
        }
    }
    pub fn plane_mut(&mut self, mask: bool) -> &mut Tiles {
        if mask && let Some(m) = &mut self.mask {
            return m;
        }
        &mut self.pixels
    }
}
impl Document {
    pub fn layer(&self, id: LayerId) -> Option<&Layer> {
        self.layers.iter().find(|l| l.id == id)
    }
    pub fn layer_mut(&mut self, id: LayerId) -> Option<&mut Layer> {
        self.layers.iter_mut().find(|l| l.id == id)
    }
    pub fn current_plane(&self) -> &Tiles {
        self.active_layer().plane(self.edit_mask)
    }
    pub fn ancestors(&self, id: LayerId) -> impl Iterator<Item = &Layer> {
        std::iter::successors(
            self.layer(id)
                .and_then(|l| l.parent)
                .and_then(|p| self.layer(p)),
            |l| l.parent.and_then(|p| self.layer(p)),
        )
        .take(65)
    }
    pub fn inside(&self, id: LayerId, parent: LayerId) -> bool {
        self.ancestors(id).any(|l| l.id == parent)
    }
    pub fn display_order(&self) -> Vec<usize> {
        self.tree_order(false)
    }
    /// Top to bottom, including hidden rows when searching. Build a flat
    /// sibling chain once so groups do not repeatedly scan the whole stack.
    pub fn tree_order(&self, include_folded:bool)->Vec<usize>{
        if self.layers.iter().all(|l|l.parent.is_none()){
            return (0..self.layers.len()).rev().collect();
        }
        let mut head=std::collections::HashMap::new();
        let next=self.layers.iter().enumerate().map(|(i,l)|head.insert(l.parent,i)).collect::<Vec<_>>();
        let mut out=Vec::with_capacity(next.len());
        let mut work=vec![(head.get(&None).copied(),0)];
        while let Some((mut link,depth))=work.pop(){
            if depth>64{continue;}
            // Keep stack order by putting children on top of the remaining siblings.
            while let Some(i)=link{
                if out.len()>=next.len(){return Vec::new();}
                out.push(i);
                link=next[i];
                let row=&self.layers[i];
                if row.group&&(include_folded||row.expanded)&&let Some(&first)=head.get(&Some(row.id)){
                    if link.is_some(){work.push((link,depth));}
                    work.push((Some(first),depth+1));
                    break;
                }
            }
        }
        out
    }
    pub fn canonicalize(&mut self) -> Result<(), String> {
        let order=self.tree_order(true);
        if order.len() != self.layers.len() {
            return Err("图层组存在循环或脱离目录".into());
        }
        self.layers = order
            .into_iter()
            .rev()
            .map(|i| self.layers[i].clone())
            .collect();
        Ok(())
    }
    pub fn check_tree(&self) -> Result<(), String> {
        let map: BTreeMap<_, _> = self.layers.iter().map(|l| (l.id, l)).collect();
        self.check_parents(|id| map.get(&id).copied())
    }

    pub(crate) fn check_parents<'a>(&'a self, resolve: impl Fn(LayerId) -> Option<&'a Layer>)
        -> Result<(), String>
    {
        if self.edit_mask && self.active_layer().mask.is_none() {
            return Err("当前层没有可编辑的蒙版".into());
        }
        for layer in &self.layers {
            let mut link = layer.parent;
            let mut depth = 0;
            while let Some(id) = link {
                if depth >= 64 || layer.id == id {
                    return Err("图层组超过 64 层或存在循环".into());
                }
                let parent = resolve(id).filter(|p| p.group).ok_or("图层组不存在")?;
                link = parent.parent;
                depth += 1;
            }
        }
        Ok(())
    }
    pub fn editable(&self, id: LayerId) -> bool {
        self.layer(id)
            .is_some_and(|l| !l.locked && l.visible && l.opacity != 0)
            && self
                .ancestors(id)
                .all(|l| l.visible && l.opacity != 0 && !l.locked)
    }
    pub fn effective_visible(&self, id: u64) -> bool {
        self.layer(id).is_some_and(|l| l.visible && l.opacity > 0)
            && self.ancestors(id).all(|l| l.visible && l.opacity > 0)
    }
    pub fn below(&self, id: LayerId) -> Self {
        let mut doc = self.clone();
        let stop = self.layers.iter().position(|l| l.id == id).unwrap_or(0);
        let parents: BTreeSet<_> = self.ancestors(id).map(|p| p.id).collect();
        let mut i = 0;
        doc.layers.retain(|l| {
            let include = i < stop || parents.contains(&l.id);
            i += 1;
            include
        });
        doc.paper = None;
        doc.active = doc.layers.first().map_or(0, |l| l.id);
        doc.edit_mask = false;
        doc
    }
}
impl Editor {
    pub fn edit_mask(&mut self, enabled: bool) -> bool {
        if self.drawing() || enabled && self.doc().active_layer().mask.is_none() {
            return false;
        }
        self.set_target(enabled);
        true
    }
    pub fn add_mask(&mut self, reveal: bool) -> Result<(), String> {
        self.edit("添加图层蒙版", |d| {
            if d.active_layer().locked || d.active_layer().mask.is_some() {
                return Err("当前图层已锁定或已有蒙版".into());
            }
            let mut mask = d
                .selection
                .clone()
                .unwrap_or_else(|| Selection::new(d.dimensions(), 65535));
            if !reveal {
                mask.invert();
            }
            d.active_mut().set_mask_feather(0.)?;
            mask.install_mask(d.active_mut());
            d.edit_mask = true;
            Ok(())
        })
    }
    pub fn remove_mask(&mut self, apply: bool) -> Result<(), String> {
        self.edit(
            if apply {
                "应用蒙版"
            } else {
                "删除蒙版"
            },
            |d| {
                let extent = d.dimensions();
                let l = d.active_mut();
                if l.locked || l.mask.is_none() || apply && (l.group || crate::effect::protected(l)) {
                    return Err("当前层无法应用此蒙版操作".into());
                }
                if apply {
                    let mut out = Tiles::default();
                    for (key, p) in l.pixels.iter() {
                        let page = l.mask_tile(extent,key);
                        let mask = page.as_deref();
                        let mut block = p.read_pixels().into_owned();
                        for (i, pixel) in block.iter_mut().enumerate() {
                            let alpha = mask.map_or(l.mask_default, |page| page.span(i, 1)[0][3]);
                            pixel[3] = mul(pixel[3], l.mask_strength(alpha));
                        }
                        if let Some(t) = Tile::from_pixels(block)
                            && !t.is_empty()
                        {
                            out.set(key, Some(Arc::new(t)));
                        }
                    }
                    l.pixels = out;
                }
                l.set_mask_feather(0.)?;
                l.mask = None;
                d.edit_mask = false;
                Ok(())
            },
        )
    }
    pub fn group_layers(&mut self, ids: &[LayerId]) -> Result<(), String> {
        self.edit("编组", |d| {
            let id = d.next_id();
            let parent = d.active_layer().parent;
            let mut insert = d.active_index().unwrap() + 1;
            if !ids.is_empty() {
                insert = 0;
            }
            for (index, l) in d.layers.iter_mut().enumerate() {
                if ids.contains(&l.id) {
                    if l.parent != parent || l.locked || l.lock_position {
                        return Err("请选择同一级中未锁定的图层".into());
                    }
                    insert = insert.max(index + 1);
                    l.parent = Some(id);
                }
            }
            if insert == 0 {
                return Err("请选择要编组的图层".into());
            }
            let mut group = Layer::empty(
                id,
                format!("组 {}", d.layers.iter().filter(|l| l.group).count() + 1),
            );
            group.group = true;
            group.parent = parent;
            group.passthrough = true;
            d.layers.insert(insert, group);
            d.active = id;
            d.edit_mask = false;
            d.canonicalize()
        })
    }
    pub fn ungroup(&mut self) -> Result<(), String> {
        self.edit("取消编组", |d| {
            let index = d.active_index().unwrap();
            let l = &d.layers[index];
            if !l.group || l.locked || d.layers.len() == 1 {
                return Err("没有可解散的图层组".into());
            }
            let parent = l.parent;
            let old = l.id;
            let mut active = None;
            for child in &mut d.layers {
                if child.parent == Some(old) {
                    child.parent = parent;
                    active = Some(child.id);
                }
            }
            d.layers.remove(index);
            d.active = active.unwrap_or(d.layers[index.saturating_sub(1)].id);
            d.edit_mask = false;
            d.canonicalize()
        })
    }
    pub fn reparent(&mut self, id: LayerId, group: Option<LayerId>) -> Result<(), String> {
        self.edit("移动到图层组", |d| {
            if let Some(g) = group
                && (g == id || d.inside(g, id) || d.layer(g).is_none_or(|l| !l.group || l.locked))
            {
                return Err("目标图层组无效或已锁定".into());
            }
            let layer = d.layer_mut(id).ok_or("图层不存在")?;
            if layer.locked || layer.lock_position {
                return Err("图层位置已锁定".into());
            }
            layer.parent = group;
            d.canonicalize()
        })
    }
    pub fn link_layers(&mut self, ids: &[LayerId], link: bool) -> Result<(), String> {
        self.edit("链接图层", |d| {
            if link && ids.len() < 2 {
                return Err("请选择两个或更多图层".into());
            }
            let group = if link {
                Some(
                    d.layers
                        .iter()
                        .filter_map(|l| l.link)
                        .max()
                        .unwrap_or(0)
                        .saturating_add(1),
                )
            } else {
                None
            };
            for l in &mut d.layers {
                if ids.contains(&l.id) {
                    l.link = group;
                }
            }
            Ok(())
        })
    }
    pub fn flatten_group(&mut self) -> Result<(), String> {
        self.edit("合并组", |d| {
            let l = d.active_layer().clone();
            if !l.group || l.locked {
                return Err("请先选择未锁定的图层组".into());
            }
            let mut only = d.clone();
            only.layers.retain(|p| d.inside(p.id, l.id));
            for child in &mut only.layers {
                if child.parent == Some(l.id) {
                    child.parent = None;
                }
            }
            if only.layers.iter().any(|p| {
                p.locked || l.passthrough && p.parent.is_none() && p.blend != Blend::Normal
            }) {
                return Err("组包含锁定图层或依赖下方内容的穿透混合".into());
            }
            let mut out = Tiles::default();
            for key in only.content_coords() {
                if let Some(t) = Tile::from_pixels(crate::flatten_tile(&only, key, false))
                    && !t.is_empty()
                {
                    out.set(key, Some(Arc::new(t)));
                }
            }
            let remove: BTreeSet<_> = only.layers.iter().map(|child| child.id).collect();
            d.layers.retain(|p| !remove.contains(&p.id));
            let layer = d.active_mut();
            layer.pixels = out;
            layer.group = false;
            layer.passthrough = false;
            Ok(())
        })
    }
}
