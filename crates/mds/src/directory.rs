//! The manifest names sparse plane indexes. Each index is sorted row-major
//! and independently verified, so inspecting one plane requires no others.
use crate::{INVALID, Result, Version, block::*};
use mousedraw_canvas::{Blend, Color, Coord, Depth, Document, EDGE, Layer, MAX_LAYERS, Tiles};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    io::{Read, Seek},
    sync::Arc,
};

pub(crate) type Metadata = BTreeMap<String, Arc<str>>;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub(crate) struct Plane {
    pub index: Option<Block>,
}

impl Plane {
    pub fn count(self) -> usize {
        self.index.map_or(0, |v| v.raw as usize / ENTRY)
    }

    fn check(self, grid: Coord, upper: u64) -> Result<()> {
        if let Some(index) = self.index {
            index.check(INDEX, upper)?;
            if self.count() > (grid[0] * grid[1]) as usize {
                return Err(INVALID.into());
            }
        }
        Ok(())
    }

    pub fn entries(
        self,
        stream: &mut (impl Read + Seek),
        grid: Coord,
        kind: u8,
    ) -> Result<Vec<(Coord, Block)>> {
        let Some(index) = self.index else {
            return Ok(Vec::new());
        };
        let bytes = index.read(stream)?;
        let mut entries = Vec::new();
        entries.try_reserve_exact(self.count()).map_err(|_| crate::BUDGET)?;
        let mut prior = None;
        for record in bytes.chunks_exact(ENTRY) {
            let [a, b, c, d] = record[..4].try_into().unwrap();
            let x = u32::from(u16::from_le_bytes([a, b]));
            let y = u32::from(u16::from_le_bytes([c, d]));
            if x >= grid[0] || y >= grid[1] || prior.is_some_and(|p| p >= [y, x]) {
                return Err(INVALID.into());
            }
            prior = Some([y, x]);
            let block = Block::parse(&record[4..])?;
            block.check(kind, index.at)?;
            entries.push(([x, y], block));
        }
        Ok(entries)
    }
}

pub(crate) fn record(index: &mut Vec<u8>, [x, y]: Coord, block: Block) {
    index.extend_from_slice(&(x as u16).to_le_bytes());
    index.extend_from_slice(&(y as u16).to_le_bytes());
    index.extend_from_slice(&block.wire());
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Asset {
    pub parts: Vec<Block>,
}
impl Asset {
    pub fn len(&self) -> usize {
        self.parts.iter().fold(0usize,|n,b|n.saturating_add(b.raw as usize))
    }
    pub(crate) fn check(&self, upper: u64) -> Result<()> {
        if self.parts.len() > 4096 || self.len()>isize::MAX as usize {
            return Err(INVALID.into());
        }
        for (i, block) in self.parts.iter().enumerate() {
            block.check(BLOB, upper)?;
            if i + 1 < self.parts.len() && block.raw as usize != PART {
                return Err(INVALID.into());
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct A16 {
    pub base: u16,
    pub plane: Plane,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LayerInfo {
    pub id: u64,
    pub name: String,
    visible: bool,
    locked: bool,
    lock_position: bool,
    lock_pixels: bool,
    link: Option<u64>,
    tag: u8,
    parent: Option<u64>,
    group: bool,
    expanded: bool,
    passthrough: bool,
    alpha_lock: bool,
    clip: bool,
    opacity: u16,
    fill_opacity: u16,
    blend: Blend,
    pub pixels: Plane,
    pub mask: Option<Plane>,
    mask_enabled: bool,
    mask_default: u16,
    mask_density: u16,
    mask_linked: bool,
    pub metadata: Metadata,
}

impl LayerInfo {
    pub fn capture(l: &Layer, pixels: Plane, mask: Option<Plane>) -> Self {
        Self {
            id: l.id,
            name: l.name.clone(),
            visible: l.visible,
            locked: l.locked,
            lock_position: l.lock_position,
            lock_pixels: l.lock_pixels,
            link: l.link,
            tag: l.tag,
            parent: l.parent,
            group: l.group,
            expanded: l.expanded,
            passthrough: l.passthrough,
            alpha_lock: l.alpha_lock,
            clip: l.clip,
            opacity: l.opacity,
            fill_opacity: l.fill_opacity,
            blend: l.blend,
            pixels,
            mask,
            mask_enabled: l.mask_enabled,
            mask_default: l.mask_default,
            mask_density: l.mask_density,
            mask_linked: l.mask_linked,
            metadata: l.metadata.clone(),
        }
    }
    pub fn layer(&self) -> Layer {
        Layer {
            id: self.id,
            name: self.name.clone(),
            visible: self.visible,
            locked: self.locked,
            lock_position: self.lock_position,
            lock_pixels: self.lock_pixels,
            link: self.link,
            tag: self.tag,
            parent: self.parent,
            group: self.group,
            expanded: self.expanded,
            passthrough: self.passthrough,
            alpha_lock: self.alpha_lock,
            clip: self.clip,
            opacity: self.opacity,
            fill_opacity: self.fill_opacity,
            blend: self.blend,
            pixels: Tiles::default(),
            mask: self.mask.map(|_| Tiles::default()),
            mask_enabled: self.mask_enabled,
            mask_default: self.mask_default,
            mask_density: self.mask_density,
            mask_linked: self.mask_linked,
            metadata: self.metadata.clone(),
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Manifest {
    pub version: Version,
    pub previous: Option<Block>,
    pub preview: Option<Block>,
    pub size: Coord,
    pub dpi: f32,
    pub depth: Depth,
    pub paper: Option<Color>,
    pub active: u64,
    pub edit_mask: bool,
    pub layers: Vec<LayerInfo>,
    pub selection: Option<A16>,
    pub metadata: Metadata,
    pub planes: BTreeMap<String, Plane>,
    pub assets: BTreeMap<String, Asset>,
    // Omitted for ordinary MDS 2 files. Pre-extension readers strictly
    // reject this field on large projects rather than discard it.
    #[serde(default,skip_serializing_if="Vec::is_empty")]
    pub fields: Vec<crate::fields::Field>,
}

impl Manifest {
    pub fn read(input: &mut (impl Read + Seek), root: Block) -> Result<Self> {
        let bytes = root.read(input)?;
        let body: Self = serde_json::from_slice(&bytes).map_err(|_| INVALID)?;
        body.check(root.at)?;
        Ok(body)
    }

    pub fn shell(&self) -> Document {
        Document {
            width: self.size[0],
            height: self.size[1],
            dpi: self.dpi,
            depth: self.depth,
            paper: self.paper,
            active: self.active,
            edit_mask: self.edit_mask,
            layers: self.layers.iter().map(LayerInfo::layer).collect(),
            selection: None,
            metadata: self.metadata.clone(),
            assets: Default::default(),
            planes: Default::default(),
        }
    }
    pub fn grid(&self) -> Coord {
        self.size.map(|n| n.div_ceil(EDGE))
    }

    pub fn check(&self, upper: u64) -> Result<()> {
        if self.version.generation == 0
            || self.layers.is_empty()
            || self.layers.len() > MAX_LAYERS
            || self.planes.len() > 4096
            || self.assets.len() > 16384
        {
            return Err(INVALID.into());
        }
        if let Some(previous) = self.previous {
            previous.check(ROOT, upper)?;
        }
        if let Some(cover) = self.preview {
            cover.check(THUMB, upper)?;
        }
        crate::fields::check(self,upper)?;
        self.shell().validate()?;
        let grid = self.grid();
        for info in &self.layers {
            info.pixels.check(grid, upper)?;
            if let Some(mask) = info.mask {
                mask.check(grid, upper)?;
            }
        }
        for plane in self.planes.values() {
            plane.check(grid, upper)?;
        }
        if let Some(sel) = self.selection {
            sel.plane.check(grid, upper)?;
        }
        for asset in self.assets.values() {
            asset.check(upper)?;
        }
        Ok(())
    }

    /// Charge the worst-case unshared expansion before allocating pages.
    /// A small, highly compressible index cannot bypass the load budget.
    pub fn required(&self, root: Block) -> usize {
        let mut bytes = manifest_memory(root).saturating_add(crate::fields::required(&self.fields,None));
        // The optional PNG is checked before loading the planes. Compressed
        // blocks can have both encoded and decoded buffers live at once.
        let mut scratch=self.preview.map_or(0,|p|{
            p.raw as usize+if p.codec==1{p.stored as usize}else{0}
        });
        let mut charge = |plane: Plane, per_page: usize| {
            // The previous tile can remain resident while the next raw
            // block, decoded tile and optional compact rows are assembled.
            if plane.count()!=0{scratch=scratch.max(per_page*2);}
            bytes = bytes.saturating_add(plane.count().saturating_mul(per_page + 512));
        };
        for layer in &self.layers {
            charge(layer.pixels, mousedraw_canvas::tiles::BYTES);
            if let Some(mask) = layer.mask {
                charge(mask, mousedraw_canvas::tiles::BYTES);
            }
        }
        for &plane in self.planes.values() {
            charge(plane, mousedraw_canvas::tiles::BYTES);
        }
        if let Some(sel) = self.selection {
            charge(sel.plane, mousedraw_canvas::PIXELS * 2);
        }
        for asset in self.assets.values() {
            bytes=bytes.saturating_add(asset_charge(asset));
            bytes = bytes.saturating_add(asset.len().saturating_mul(2));
        }
        bytes.saturating_add(scratch)
    }
}

/// Logical keys and block references survive payload deduplication. Cover
/// the per-key state, physical-identity lookup and the saved stamp.
pub(crate) fn asset_charge(asset:&Asset)->usize{
    512+asset.parts.len()*192
}

pub(crate) fn manifest_memory(root: Block) -> usize {
    root.raw as usize * 5 + 64 * 1024
}
