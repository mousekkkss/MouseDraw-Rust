//! Authoritative straight-alpha pixels. UI previews never enter this crate.
mod composite;
mod kernels;
pub use kernels::Coverage;
/// Combine equal-length contiguous selection spans, dispatching once per span.
pub fn combine_coverage(a:&[u16], b:&[u16], out:&mut [u16], op:Coverage) {
    kernels::Engine::native().coverage(a,b,out,op);
}
mod descriptor_cache;
pub mod effect;
pub mod style;
mod style_bounds;
/// Release disposable layer programs and mask samples on memory pressure.
pub fn trim_layer_caches() {
    effect::trim_descriptors();
    style::trim_descriptors();
    feather::trim();
}
pub mod vector_mask;
pub mod feather;
pub mod history;
mod layers;
mod reorder;
pub use reorder::Placement;
mod selection;
pub mod tiles;
mod tree;
pub use tree::LAYER_TAGS;
pub use composite::{CompositeRows, DisplayBackdrop, flatten_tile, sample, sample_span};
pub use history::{Change, Editor, HistoryId, StrokeSpec, Suspended};
pub use mousedraw_ink::blend::{Blend, PaintMode, blend, blend_at, interpolate, mul};
pub use mousedraw_ink::{Brush, Color, InkPoint, Tool};
pub use selection::{Selection, SelectionPage, SelectionToken};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, sync::Arc};
pub use tiles::{CLEAR, EDGE, PIXELS, SIDE, Tile, Tiles, TilesToken};

pub type Coord = [u32; 2];
pub type LayerId = u64;
pub const MAX_SIDE: u32 = 65536;
pub const MAX_LAYERS: usize = 512;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Depth {
    Eight,
    Sixteen,
}

#[derive(Clone)]
pub struct Layer {
    /// Namespaced JSON for editable features and unrecognized legacy settings.
    /// Keys are data, never commands or filesystem paths.
    pub metadata: BTreeMap<String, Arc<str>>,
    pub id: LayerId,
    pub name: String,
    pub visible: bool,
    pub locked: bool,
    pub lock_position: bool,
    pub lock_pixels: bool,
    pub link: Option<LayerId>,
    pub tag: u8,
    pub parent: Option<LayerId>,
    pub group: bool,
    pub expanded: bool,
    pub passthrough: bool,
    pub alpha_lock: bool,
    pub clip: bool,
    pub opacity: u16,
    pub fill_opacity: u16,
    pub blend: Blend,
    pub pixels: Tiles,
    pub mask: Option<Tiles>,
    pub mask_enabled: bool,
    pub mask_default: u16,
    pub mask_density: u16,
    pub mask_linked: bool,
}
impl Layer {
    pub fn forget_exterior(&mut self,mask:bool){
        self.metadata.remove(if mask{"mousedraw.crop.mask"}else{"mousedraw.crop.pixels"});
    }
    pub fn empty(id: LayerId, name: impl Into<String>) -> Self {
        Self {
            metadata: Default::default(),
            id,
            name: name.into(),
            visible: true,
            locked: false,
            lock_position: false,
            lock_pixels: false,
            link: None,
            tag: 0,
            parent: None,
            group: false,
            expanded: true,
            passthrough: false,
            alpha_lock: false,
            opacity: u16::MAX,
            fill_opacity: u16::MAX,
            blend: Blend::Normal,
            pixels: Tiles::default(),
            clip: false,
            mask: None,
            mask_enabled: true,
            mask_default: 0,
            mask_density: u16::MAX,
            mask_linked: true,
        }
    }
}

#[derive(Clone)]
pub struct Document {
    /// Opaque extension payloads are shared by snapshots and private to this project.
    pub metadata: BTreeMap<String, Arc<str>>,
    pub assets: BTreeMap<String, Arc<[u8]>>,
    /// Extra full-size planes, e.g. a filter source, channel or protection mask.
    pub planes: BTreeMap<String, Tiles>,
    pub width: u32,
    pub height: u32,
    pub dpi: f32,
    pub depth: Depth,
    /// Back to front. The bottom layer is index 0.
    pub layers: Vec<Layer>,
    pub active: LayerId,
    pub edit_mask: bool,
    pub selection: Option<Selection>,
    /// Display paper. A virtual paper never changes raw layer pixels.
    pub paper: Option<Color>,
}
impl Document {
    pub fn new(width: u32, height: u32, depth: Depth) -> Result<Self, String> {
        let doc = Self {
            metadata: Default::default(),
            assets: Default::default(),
            planes: Default::default(),
            width,
            height,
            dpi: 300.,
            depth,
            layers: vec![Layer::empty(1, "图层 1")],
            active: 1,
            edit_mask: false,
            selection: None,
            paper: Some([65535; 4]),
        };
        doc.validate()?;
        Ok(doc)
    }
    pub fn validate(&self) -> Result<(), String> {
        self.validate_with_index(&mut tree::Index::new())
    }

    // The caller keeps the table local to this validation. Never cache
    // positions across reorders or changes to the public layer vector.
    fn validate_with_index(&self, ids: &mut tree::Index) -> Result<(), String> {
        if !(1..=MAX_SIDE).contains(&self.width)
            || !(1..=MAX_SIDE).contains(&self.height)
            || !self.dpi.is_finite()
            || self.dpi <= 0.
        {
            return Err("无效的画布尺寸或分辨率".into());
        }
        if !(1..=MAX_LAYERS).contains(&self.layers.len()) || self.active_index().is_none() {
            return Err("无效的图层目录".into());
        }
        for (pos, l) in self.layers.iter().enumerate() {
            if l.id == 0 || !ids.insert(&self.layers, pos) {
                return Err("图层标识冲突".into());
            }
            for plane in std::iter::once(&l.pixels).chain(l.mask.iter()) {
                if !plane.within(self.width.div_ceil(EDGE), self.height.div_ceil(EDGE)) {
                    return Err("工程含越界图块".into());
                }
            }
        }
        if self
            .planes
            .values()
            .any(|t| !t.within(self.width.div_ceil(EDGE), self.height.div_ceil(EDGE)))
        {
            return Err("工程附加通道含越界图块".into());
        }
        self.check_parents(|id| ids.find(&self.layers, id))?;
        if let Some(s) = &self.selection
            && s.size() != self.dimensions()
        {
            return Err("选区尺寸不匹配".into());
        }
        Ok(())
    }
    pub fn dimensions(&self) -> [u32; 2] {
        [self.width, self.height]
    }
    pub fn active_index(&self) -> Option<usize> {
        self.layers.iter().position(|l| l.id == self.active)
    }
    pub fn active_layer(&self) -> &Layer {
        &self.layers[self.active_index().expect("valid active layer")]
    }
    pub fn active_mut(&mut self) -> &mut Layer {
        let i = self.active_index().expect("valid active layer");
        &mut self.layers[i]
    }
    pub fn stored_tiles(&self) -> usize {
        self.layers
            .iter()
            .map(|l| l.pixels.len() + l.mask.as_ref().map_or(0, Tiles::len))
            .chain(self.planes.values().map(Tiles::len))
            .sum()
    }
    pub fn content_coords(&self) -> std::collections::BTreeSet<Coord> {
        self.content_in([0, 0], [u32::MAX; 2])
    }
    pub fn content_in(&self, lo: Coord, hi: Coord) -> std::collections::BTreeSet<Coord> {
        if style::present(self){return self.styled_coords(lo,hi);}
        let mut keys = std::collections::BTreeSet::new();
        if hi[0] < lo[0] || hi[1] < lo[1] { return keys; }
        let cells = (u64::from(hi[0] - lo[0]) + 1)
            .saturating_mul(u64::from(hi[1] - lo[1]) + 1);
        for layer in &self.layers {
            if !layer.visible || layer.group || layer.opacity == 0 || layer.fill_opacity == 0
                || layer.pixels.is_empty()
                || layer.parent.is_some() && self.ancestors(layer.id)
                    .any(|p| !p.visible || p.opacity == 0 || p.fill_opacity == 0)
            {
                continue;
            }
            // Deduplicate as we visit. A flattened iterator can materialize
            // one coordinate per layer even when all cover the same viewport.
            let visible = layer.pixels.window(lo, hi).map(|(c, _)| c);
            if keys.is_empty() {
                keys = visible.collect();
            } else {
                keys.extend(visible);
            }
            if keys.len() as u64 == cells { break; }
        }
        keys
    }
    pub fn tile_size(&self, [cx, cy]: Coord) -> [u32; 2] {
        [
            self.width.saturating_sub(cx.saturating_mul(EDGE)).min(EDGE),
            self.height
                .saturating_sub(cy.saturating_mul(EDGE))
                .min(EDGE),
        ]
    }
    pub fn next_id(&self) -> u64 {
        self.layers
            .iter()
            .map(|l| l.id)
            .max()
            .unwrap_or(0)
            .checked_add(1)
            .unwrap_or_else(|| {
                (1..)
                    .find(|id| self.layers.iter().all(|l| l.id != *id))
                    .unwrap()
            })
    }
}
pub fn rgba8(color: Color) -> [u8; 4] {
    color.map(|c| ((u32::from(c) + 128) / 257) as u8)
}
pub fn rgba16(color: [u8; 4]) -> Color {
    color.map(|c| u16::from(c) * 257)
}
