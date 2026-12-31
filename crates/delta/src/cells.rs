//! Canonical logical fields. Empty planes, absent masks and implicit
//! selection coverage are distinct values even when no pixel page exists.
use crate::{Digest, INVALID, LARGE, MAX_ENTRIES, Result, cache, wire};
use mousedraw_canvas::{
    Blend, Coord, Depth, Document, EDGE, Layer, MAX_LAYERS, MAX_SIDE, Tile, Tiles, tiles,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
};

pub(super) type Inventory = BTreeMap<Key, Digest>;
pub(super) const PART: usize = tiles::BYTES;
pub(super) const MAX_PARTS: usize = 32768;
pub(super) const MAX_FIELD: usize = 16 << 20;

#[derive(Serialize, Deserialize, Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(super) enum Key {
    Geometry,
    Dpi,
    Paper,
    Active,
    Order,
    Layer(u64),
    Meta(String),
    LayerMeta(u64, String),
    Extra(String),
    Selection,
    Asset(String),
    Pixels(u64, Coord),
    Mask(u64, Coord),
    Channel(String, Coord),
    Coverage(Coord),
    Piece(String, u32),
}

impl Key {
    pub fn is_page(&self) -> bool {
        matches!(
            self,
            Key::Pixels(..) | Key::Mask(..) | Key::Channel(..) | Key::Coverage(..)
        )
    }
    pub fn size(&self) -> usize {
        match self {
            Key::Meta(s)
            | Key::Extra(s)
            | Key::Asset(s)
            | Key::Piece(s, _)
            | Key::Channel(s, _)
            | Key::LayerMeta(_, s) => s.len(),
            _ => 0,
        }
    }
    pub fn check(&self) -> Result<()> {
        if self.size() > 4096 {
            return Err(LARGE.into());
        }
        match self {
            Key::Layer(0) | Key::LayerMeta(0, _) | Key::Pixels(0, _) | Key::Mask(0, _) => {
                Err(INVALID.into())
            }
            Key::Pixels(_, p) | Key::Mask(_, p) | Key::Channel(_, p) | Key::Coverage(p)
                if p.iter().any(|&i| i >= MAX_SIDE.div_ceil(EDGE)) =>
            {
                Err(INVALID.into())
            }
            Key::Piece(_, i) if *i as usize >= MAX_PARTS => Err(INVALID.into()),
            _ => Ok(()),
        }
    }
    pub fn check_len(&self, len: usize) -> Result<()> {
        let valid = match self {
            Key::Pixels(..) | Key::Mask(..) | Key::Channel(..) => len == tiles::BYTES,
            Key::Coverage(_) => len == tiles::PIXELS * 2,
            Key::Piece(..) => (1..=PART).contains(&len),
            Key::Meta(_) | Key::LayerMeta(..) | Key::Layer(_) => len <= MAX_FIELD,
            Key::Extra(_) => len == 0,
            Key::Order => len <= MAX_LAYERS * 10 + 8,
            _ => len <= 64,
        };
        if !valid {
            return Err(INVALID.into());
        }
        Ok(())
    }
    pub fn dependencies(&self, set: &mut BTreeSet<Key>) {
        if self.is_page() {
            set.insert(Key::Geometry);
        }
        match self {
            Key::Pixels(id, _) | Key::Mask(id, _) | Key::LayerMeta(id, _) => {
                set.insert(Key::Layer(*id));
            }
            Key::Channel(name, _) => {
                set.insert(Key::Extra(name.clone()));
            }
            Key::Coverage(_) => {
                set.insert(Key::Selection);
            }
            Key::Piece(name, _) => {
                set.insert(Key::Asset(name.clone()));
            }
            _ => {}
        }
    }
    pub fn label(&self) -> String {
        match self {
            Key::Pixels(id, [x, y]) => format!("图层 {id} 图块 ({x},{y})"),
            Key::Mask(id, [x, y]) => format!("图层 {id} 蒙版 ({x},{y})"),
            Key::Layer(id) => format!("图层 {id} 属性"),
            Key::LayerMeta(id, _) => format!("图层 {id} 元数据"),
            Key::Meta(_) => "工程元数据".into(),
            Key::Coverage([x, y]) => format!("选区图块 ({x},{y})"),
            Key::Channel(_, [x, y]) => format!("扩展面图块 ({x},{y})"),
            Key::Extra(_) => "扩展面".into(),
            Key::Asset(_) | Key::Piece(_, _) => "工程附件".into(),
            Key::Active => "活动层与蒙版编辑状态".into(),
            Key::Order => "图层顺序".into(),
            Key::Geometry => "画布尺寸或位深".into(),
            Key::Dpi => "画布分辨率".into(),
            Key::Paper => "纸张颜色".into(),
            Key::Selection => "选区默认覆盖".into(),
        }
    }
}

#[derive(Serialize, Deserialize)]
pub(super) struct Geometry(pub Coord, pub Depth);

#[derive(Serialize, Deserialize)]
pub(super) struct Asset {
    pub len: u64,
    pub content: Digest,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Settings {
    name: String,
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
    mask: bool,
    mask_enabled: bool,
    mask_default: u16,
    mask_density: u16,
    mask_linked: bool,
}

impl Settings {
    fn from(l: &Layer) -> Self {
        Self {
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
            mask: l.mask.is_some(),
            mask_enabled: l.mask_enabled,
            mask_default: l.mask_default,
            mask_density: l.mask_density,
            mask_linked: l.mask_linked,
        }
    }
    pub fn restore(self, id: u64, old: Option<Layer>) -> Layer {
        let prev = old.unwrap_or_else(|| Layer::empty(id, ""));
        Layer {
            id,
            name: self.name,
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
            mask: self.mask.then(|| prev.mask.unwrap_or_default()),
            mask_enabled: self.mask_enabled,
            mask_default: self.mask_default,
            mask_density: self.mask_density,
            mask_linked: self.mask_linked,
            metadata: prev.metadata,
            pixels: prev.pixels,
        }
    }
}

pub(super) fn hash(bytes: &[u8]) -> Digest {
    Sha256::new()
        .chain_update(b"MouseDraw/value/1")
        .chain_update(bytes)
        .finalize()
        .into()
}

// A full inventory can visit every layer, mask and extension plane.
// Borrow raw pages, and write packed rows into the transient wire buffer
// without retaining a second 128 KiB copy on each source page.
pub(super) fn tile_bytes(page: &Tile) -> Cow<'_, [u8]> {
    if let Some(pixels) = page.contiguous_pixels() {
        return color_bytes(pixels);
    }
    #[cfg(target_endian = "little")]
    {
        let mut bytes = vec![0; tiles::BYTES];
        if let Ok(view) = bytemuck::try_cast_slice_mut(&mut bytes) {
            page.copy_pixels(view);
            return Cow::Owned(bytes);
        }
    }
    let mut bytes = Vec::with_capacity(tiles::BYTES);
    let mut line = [[0;4];tiles::SIDE];
    for y in 0..tiles::SIDE {
        bytes.extend_from_slice(&color_bytes(page.scan(y * tiles::SIDE, &mut line)));
    }
    Cow::Owned(bytes)
}

fn color_bytes(pixels: &[[u16; 4]]) -> Cow<'_, [u8]> {
    #[cfg(target_endian = "little")]
    {
        Cow::Borrowed(bytemuck::cast_slice(pixels))
    }
    #[cfg(target_endian = "big")]
    {
        Cow::Owned(
            pixels
                .iter()
                .flatten()
                .flat_map(|x| x.to_le_bytes())
                .collect(),
        )
    }
}

pub(super) fn coverage_bytes(pixels: &[u16]) -> Cow<'_, [u8]> {
    #[cfg(target_endian = "little")]
    {
        Cow::Borrowed(bytemuck::cast_slice(pixels))
    }
    #[cfg(target_endian = "big")]
    {
        Cow::Owned(pixels.iter().flat_map(|x| x.to_le_bytes()).collect())
    }
}

pub(super) fn read<'a>(d: &'a Document, key: &Key) -> Result<Cow<'a, [u8]>> {
    let layer = |id: u64| d.layers.iter().find(|l| l.id == id).ok_or(INVALID);
    let raw: Cow<'a, [u8]> = match key {
        Key::Geometry => wire::pack(&Geometry(d.dimensions(), d.depth))?.into(),
        Key::Dpi => wire::pack(&d.dpi.to_bits())?.into(),
        Key::Paper => wire::pack(&d.paper)?.into(),
        Key::Active => wire::pack(&(d.active, d.edit_mask))?.into(),
        Key::Order => wire::pack(&d.layers.iter().map(|l| l.id).collect::<Vec<_>>())?.into(),
        Key::Layer(id) => wire::pack(&Settings::from(layer(*id)?))?.into(),
        Key::Meta(k) => Cow::Borrowed(d.metadata.get(k).ok_or(INVALID)?.as_bytes()),
        Key::LayerMeta(id, k) => {
            Cow::Borrowed(layer(*id)?.metadata.get(k).ok_or(INVALID)?.as_bytes())
        }
        Key::Extra(_) => Cow::Borrowed(&[]),
        Key::Selection => wire::pack(&d.selection.as_ref().ok_or(INVALID)?.base())?.into(),
        Key::Asset(k) => {
            let bytes = d.assets.get(k).ok_or(INVALID)?;
            wire::pack(&Asset {
                len: bytes.len() as u64,
                content: cache::asset(bytes)?.content,
            })?
            .into()
        }
        Key::Piece(k, i) => {
            let bytes = d.assets.get(k).ok_or(INVALID)?;
            let at = *i as usize * PART;
            Cow::Borrowed(bytes.get(at..bytes.len().min(at + PART)).ok_or(INVALID)?)
        }
        Key::Pixels(id, p) => tile_bytes(layer(*id)?.pixels.tile(*p).ok_or(INVALID)?),
        Key::Mask(id, p) => tile_bytes(
            layer(*id)?
                .mask
                .as_ref()
                .and_then(|m| m.tile(*p))
                .ok_or(INVALID)?,
        ),
        Key::Channel(name, p) => tile_bytes(
            d.planes
                .get(name)
                .and_then(|m| m.tile(*p))
                .ok_or(INVALID)?,
        ),
        Key::Coverage(p) => coverage_bytes(
            d.selection
                .as_ref()
                .and_then(|s| s.page(*p))
                .ok_or(INVALID)?,
        ),
    };
    key.check_len(raw.len())?;
    Ok(raw)
}

fn add(m: &mut Inventory, key: Key, value: Digest) -> Result<()> {
    key.check()?;
    if m.len() >= MAX_ENTRIES {
        return Err(LARGE.into());
    }
    if m.insert(key, value).is_some() {
        return Err(INVALID.into());
    }
    Ok(())
}

fn field(m: &mut Inventory, doc: &Document, key: Key) -> Result<()> {
    let raw = read(doc, &key)?;
    add(m, key, hash(&raw))
}

fn pages(m: &mut Inventory, plane: &Tiles, make: impl Fn(Coord) -> Key) -> Result<()> {
    if plane.is_empty() {
        return Ok(());
    }
    for &(coord, h) in cache::plane(plane).iter() {
        add(m, make(coord), h)?;
    }
    Ok(())
}

pub(super) fn collect(d: &Document, context: bool) -> Result<Inventory> {
    d.validate()?;
    let mut m = BTreeMap::new();
    for key in [Key::Geometry, Key::Dpi, Key::Paper, Key::Order] {
        field(&mut m, d, key)?;
    }
    if !context {
        field(&mut m, d, Key::Active)?;
    }
    for l in &d.layers {
        field(&mut m, d, Key::Layer(l.id))?;
        for k in l.metadata.keys() {
            field(&mut m, d, Key::LayerMeta(l.id, k.clone()))?;
        }
        if !context {
            pages(&mut m, &l.pixels, |p| Key::Pixels(l.id, p))?;
        }
        if let Some(mask) = &l.mask {
            pages(&mut m, mask, |p| Key::Mask(l.id, p))?;
        }
    }
    for k in d.metadata.keys() {
        field(&mut m, d, Key::Meta(k.clone()))?;
    }
    for (name, plane) in &d.planes {
        field(&mut m, d, Key::Extra(name.clone()))?;
        pages(&mut m, plane, |p| Key::Channel(name.clone(), p))?;
    }
    for (name, data) in &d.assets {
        let blocks = cache::asset(data)?;
        let descriptor = wire::pack(&Asset {
            len: data.len() as u64,
            content: blocks.content,
        })?;
        add(&mut m, Key::Asset(name.clone()), hash(&descriptor))?;
        for (i, &h) in blocks.parts.iter().enumerate() {
            add(&mut m, Key::Piece(name.clone(), i as u32), h)?;
        }
    }
    if let Some(selection) = &d.selection {
        field(&mut m, d, Key::Selection)?;
        for &(p, h) in cache::selection(selection).iter() {
            add(&mut m, Key::Coverage(p), h)?;
        }
    }
    Ok(m)
}
