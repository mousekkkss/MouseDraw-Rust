//! Snapshot only the visible leaves. Query the sparse rows and columns
//! inside the viewport, including the halo required for filtered edges.
use egui::{Pos2, Rect, Vec2, pos2, vec2};
use mousedraw_canvas::{Blend, Coord, Document, EDGE, Layer, LayerId, Tile, Tiles, feather, mul};
use std::{
    collections::BTreeMap,
    sync::{Arc, Weak, atomic::AtomicUsize},
};

mod index;
use index::Stacks;

#[cfg(test)]
thread_local! {
    static KEEP_MASKED_BACKDROP: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
pub(crate) fn keep_masked_backdrop<T>(draw: impl FnOnce() -> T) -> T {
    struct Reset(bool);
    impl Drop for Reset {
        fn drop(&mut self) { KEEP_MASKED_BACKDROP.set(self.0); }
    }
    let _reset = Reset(KEEP_MASKED_BACKDROP.replace(true));
    draw()
}

// With a full Normal replacement the shader returns the source word for
// word. Both mask factors must be full at every texel. Keep the actual
// mask references on the visible leaf so that a new hole invalidates it.
#[derive(Clone, Copy)]
struct Coverage<'a> {
    raster: Option<(&'a Tiles, u16)>,
    vector: Option<(&'a Tiles, u16)>,
}

impl<'a> Coverage<'a> {
    fn replacement(
        layer: &'a Layer,
        vector: impl FnOnce() -> Option<(&'a Tiles, u16)>,
        feathered: impl FnOnce() -> bool,
    ) -> Option<Self> {
        if layer.clip || layer.blend != Blend::Normal
            || layer.opacity != u16::MAX || layer.fill_opacity != u16::MAX
        {
            return None;
        }
        let raster = layer.mask.as_ref().filter(|_| layer.mask_enabled && layer.mask_density != 0)
            .map(|tiles| (tiles, layer.mask_default));
        if raster.is_some() && feathered() { return None; }
        let vector = vector();
        #[cfg(test)]
        if (raster.is_some() || vector.is_some()) && KEEP_MASKED_BACKDROP.get() { return None; }
        Some(Self { raster, vector })
    }

    #[inline]
    fn covers(self, coord: Coord, tile: &Tile) -> bool {
        let full = |(tiles, default): (&Tiles, u16)| {
            tiles.tile(coord).map_or(default == u16::MAX, |p| p.is_opaque())
        };
        self.raster.is_none_or(full) && self.vector.is_none_or(full) && tile.is_opaque()
    }
}

pub(crate) const PAGE: u32 = 512;
pub(crate) const RAW_PER_PAGE: u32 = (PAGE / EDGE) * (PAGE / EDGE);
pub(crate) const MAX_PAGES: u32 = 64;
pub(crate) const RAW_CAPACITY: u32 = RAW_PER_PAGE * MAX_PAGES;
const MAX_SCENE_ENTRIES: usize = 256 * 1024;
const MAX_GROUP_DEPTH: usize = 8;

// Bits 0..=7 encode the blend mode, 8 marks clipping, 16..=31
// carry the normalized opacity. The remaining bits bracket local groups.
const OPEN: u32 = 1 << 9;
const CLOSE: u32 = 1 << 10;
const PASS: u32 = 1 << 11;
const SAVE: u32 = 1 << 12;
const REPLAY: u32 = 1 << 13;
const ADJUST: u32 = 1 << 14;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Style {
    pub mode: u32,
    pub clipped: bool,
    pub opacity: u16,
    pub default: u16,
    pub density: u16,
    pub vector_base:u16,
    // The source slot is unused for an adjustment, which operates on the
    // current backdrop. 1 means invert, 2..=255 are posterization levels,
    // and 256 selects four independent table pages in the next record.
    pub adjustment: u16,
}

#[derive(Clone)]
pub(crate) struct Leaf {
    // Presentation detail only. Identity still refers to the exact paint,
    // mask and vector pages, including when switching the active layer.
    pub inline: bool,
    pub channels: Option<Arc<crate::ChannelPages>>,
    pub color: Option<Arc<Tile>>,
    pub mask: Option<Arc<Tile>>,
    pub soft: Option<Arc<feather::Source>>,
    pub vector: Option<Arc<Tile>>,
    pub style: Style,
}

pub(crate) struct Identity {
    channels: Option<Weak<crate::ChannelPages>>,
    pub(crate) color: Option<Weak<Tile>>,
    pub(crate) mask: Option<Weak<Tile>>,
    soft: Option<Box<feather::Stamp>>,
    pub(crate) vector: Option<Weak<Tile>>,
    style: Style,
}

impl Identity {
    /// A smaller rectangle is safe only when the output has the same
    /// pointwise operations. A feathered mask can change across page edges.
    pub fn same_operations(&self, leaf: &Leaf) -> bool {
        self.soft.is_none() && leaf.soft.is_none() && self.same_settings(leaf)
    }

    fn same_settings(&self, leaf: &Leaf) -> bool {
        self.style == leaf.style
            && self.channels.as_ref().map(Weak::as_ptr) == leaf.channels.as_ref().map(Arc::as_ptr)
    }

    pub fn matches(&self, leaf: &Leaf) -> bool {
        let unchanged = |old: &Option<Weak<Tile>>, now: &Option<Arc<Tile>>| match (old, now) {
            (Some(old), Some(tile)) => tile.matches_storage(old),
            (None, None) => true,
            _ => false,
        };
        self.same_settings(leaf)
            && unchanged(&self.color, &leaf.color)
            && unchanged(&self.mask, &leaf.mask)
            && unchanged(&self.vector, &leaf.vector)
            && match (&self.soft,&leaf.soft) {
                (None,None) => true,
                (Some(old),Some(current)) => old.matches(current),
                _ => false,
            }
    }
}

impl Leaf {
    fn marker(mode: u32) -> Self {
        Self {
            inline: false,
            channels: None,
            color: None,
            mask: None,
            soft: None,
            vector: None,
            style: Style {
                mode,
                clipped: false,
                opacity: u16::MAX,
                default: u16::MAX,
                density: 0,
                vector_base:u16::MAX,
                adjustment: 0,
            },
        }
    }
    fn capture(soft: Option<Arc<feather::Source>>, layer: &Layer, coord: Coord, tile: Option<&Arc<Tile>>, opacity: u16,
        vector:Option<(&mousedraw_canvas::Tiles,u16)>) -> Self {
        let mask = layer
            .mask
            .as_ref()
            .filter(|_| layer.mask_enabled && layer.mask_density > 0);
        let style = Style {
            mode: layer.blend as u32,
            clipped: layer.clip,
            opacity,
            vector_base:vector.map_or(u16::MAX,|(_,a)|a),
            adjustment: 0,
            default: if mask.is_some() {
                layer.mask_default
            } else {
                u16::MAX
            },
            density: if mask.is_some() {
                layer.mask_density
            } else {
                0
            },
        };
        Self {
            inline: false,
            channels: None,
            color: tile.cloned(),
            mask: mask.filter(|_|soft.is_none()).and_then(|raw|raw.tile(coord)).cloned(),
            soft,
            vector: vector.and_then(|(plane,_)|plane.tile(coord)).cloned(),
            style,
        }
    }
    fn constant_background(&self) -> bool {
        self.soft.is_none()
            && self.color.as_ref().is_some_and(|p|p.packed_solid().is_some())
            && self.mask.as_ref().is_none_or(|p|p.packed_solid().is_some())
            && self.vector.as_ref().is_none_or(|p|p.packed_solid().is_some())
    }

    // Use the free op bit to reinterpret two pairs of slot indices as
    // straight RGBA16. Resolve constant masks in exactly opacity_at order.
    pub fn inline_record(&self) -> [u32;4] {
        debug_assert!(self.inline && self.constant_background());
        let s=self.style;
        let [r,g,b,a]=self.color.as_ref().unwrap().pixel(0).map(u32::from);
        let mut opacity=s.opacity;
        if s.density!=0 {
            let raw=self.mask.as_ref().map_or(s.default,|p|p.pixel(0)[3]);
            opacity=mul(opacity, !mul(!raw,s.density));
        }
        opacity=mul(opacity,self.vector.as_ref().map_or(s.vector_base,|p|p.pixel(0)[3]));
        [r | g<<16, b | a<<16, s.mode | (u32::from(s.clipped)<<8) | (1<<15) | (u32::from(opacity)<<16), 0]
    }

    pub fn identity(&self,coord: Coord) -> Identity {
        Identity {
            channels: self.channels.as_ref().map(Arc::downgrade),
            color: self.color.as_ref().map(Arc::downgrade),
            mask: self.mask.as_ref().map(Arc::downgrade),
            soft: self.soft.as_ref().map(|m|m.stamp(coord)),
            vector: self.vector.as_ref().map(Arc::downgrade),
            style: self.style,
        }
    }
}

pub(crate) struct Stack {
    pub coord: Coord,
    pub leaves: Vec<Leaf>,
    pub grouped: bool,
    // A missing or invisible base must break the previous clipping chain.
    base: usize,
}

impl Stack {
    pub fn sources(&self) -> u32 {
        self.leaves.iter().map(|leaf| {
            if leaf.inline { return 0; }
            let colors = if leaf.channels.is_some() { 4 } else { u32::from(leaf.color.is_some()) };
            colors + u32::from(leaf.mask.is_some() || leaf.soft.is_some()) + u32::from(leaf.vector.is_some())
        }).sum()
    }

    pub fn cost(&self) -> u32 {
        self.leaves
            .iter()
            .map(|leaf| {
                let sources = if leaf.channels.is_some() { 4 } else { 1 };
                sources + u32::from(leaf.mask.is_some() || leaf.soft.is_some()) + u32::from(leaf.vector.is_some())
            })
            .sum()
    }
    pub fn matches(&self, old: &[Identity]) -> bool {
        self.leaves.len() == old.len() && old.iter().zip(&self.leaves).all(|(id, l)| id.matches(l))
    }
}

#[derive(Clone, Copy)]
pub(crate) struct View {
    pub origin: Pos2,
    pub dx: Vec2,
    pub dy: Vec2,
}

impl View {
    pub fn document(self, p: Pos2) -> Pos2 {
        let delta = p - self.origin;
        let det = self.dx.x * self.dy.y - self.dx.y * self.dy.x;
        pos2(
            (delta.x * self.dy.y - delta.y * self.dy.x) / det,
            (delta.y * self.dx.x - delta.x * self.dx.y) / det,
        )
    }

    fn screen(self, r: Rect) -> Rect {
        let center = self.origin + self.dx * r.center().x + self.dy * r.center().y;
        let rx = self.dx * r.width() * 0.5;
        let ry = self.dy * r.height() * 0.5;
        let half = vec2(rx.x.abs() + ry.x.abs(), rx.y.abs() + ry.y.abs());
        Rect::from_min_max(center - half, center + half)
    }
}

pub(crate) struct Scene {
    pub grouped: bool,
    pub matte: Option<crate::LayerMatte>,
    pub budget: u64,
    pub lut: Option<crate::Lut>,
    pub focus: Option<Pos2>,
    pub area: Rect,
    pub view: View,
    pub size: Coord,
    pub grid: Coord,
    pub paper: [f32; 4],
    pub tiles: Vec<Stack>,
    pub level: u32,
    pub index: AtomicUsize,
}

/// A single overfull visible stack rules out every navigation level.
/// Only count independent, unclipped colours above any possible full
/// replacement. Omit masks, auxiliary tables, adjustments and clips, so
/// this can underestimate the number of raw input tiles, never overstate it.
/// The caller has already found a real visible coordinate in a flat tree.
fn raw_overflow(layers: &[Layer], active: LayerId, coord: Coord, mut slots: usize) -> bool {
    for (i, layer) in layers.iter().enumerate().rev() {
        if i < slots { return false; }
        if layer.clip || !layer.visible || mul(layer.opacity, layer.fill_opacity) == 0 { continue; }
        let Some(tile) = layer.pixels.tile(coord) else { continue; };
        if layer.blend == Blend::Normal && layer.opacity == u16::MAX && layer.fill_opacity == u16::MAX {
            // Even when both masks are present the leaf might still be opaque.
            return false;
        }
        if layer.id != active && tile.packed_solid().is_some() { continue; }
        if mousedraw_canvas::effect::compiled(layer).is_some() { continue; }
        if slots == 0 { return true; }
        slots -= 1;
    }
    false
}

impl Scene {
    #[cfg(test)]
    pub fn plan(
        doc: &Document,
        corners: [Pos2; 4],
        clip: Rect,
        ppp: f32,
        navigating: bool,
    ) -> Result<Option<Self>, ()> {
        Self::plan_with_channels(doc, corners, clip, ppp, navigating, None)
    }

    #[cfg(test)]
    pub fn plan_with_channels(
        doc: &Document,
        corners: [Pos2; 4],
        clip: Rect,
        ppp: f32,
        navigating: bool,
        channels: Option<&mut dyn crate::ChannelSource>,
    ) -> Result<Option<Self>, ()> {
        Self::plan_bounded(doc, corners, clip, ppp, navigating, channels, MAX_PAGES)
    }

    pub(crate) fn plan_bounded(
        doc: &Document,
        corners: [Pos2; 4],
        clip: Rect,
        ppp: f32,
        navigating: bool,
        channels: Option<&mut dyn crate::ChannelSource>,
        output_pages: u32,
    ) -> Result<Option<Self>, ()> {
        let size = doc.dimensions();
        if mousedraw_canvas::style::present(doc) {
            return Err(());
        }
        if size.contains(&0)
            || !ppp.is_finite()
            || ppp <= 0.
            || corners.iter().any(|p| !p.is_finite())
        {
            return Err(());
        }
        // Index sibling order once. The flat case needs neither a tree
        // allocation nor repeated scans through unrelated groups.
        let mut tree = BTreeMap::<Option<LayerId>, Vec<usize>>::new();
        if doc.layers.iter().any(|l| l.group || l.parent.is_some()) {
            if doc.check_tree().is_err() {
                return Err(());
            }
            let mut ids = std::collections::BTreeSet::new();
            for (index, layer) in doc.layers.iter().enumerate() {
                if !ids.insert(layer.id) {
                    return Err(());
                }
                tree.entry(layer.parent).or_default().push(index);
            }
        }
        let grid = size.map(|n| n.div_ceil(EDGE));
        if grid.iter().any(|&n| n > PAGE) {
            return Err(());
        }
        let view = View {
            origin: corners[0],
            dx: (corners[1] - corners[0]) / size[0] as f32,
            dy: (corners[3] - corners[0]) / size[1] as f32,
        };
        let det = view.dx.x * view.dy.y - view.dy.x * view.dx.y;
        let scale = view.dx.length().max(view.dy.length()) * ppp;
        if !det.is_finite() || det == 0. || !scale.is_finite() || scale <= 0. {
            return Err(());
        }
        let level = (-scale.log2()).floor().clamp(0., 7.) as u32;
        // Collect once for the widest neighbour footprint that might be
        // sampled this frame. The smaller atlas allocation is chosen only
        // after the actual visible, nonempty layer stacks are known.
        let widest = if navigating { crate::Navigation::coarsest(level) } else { level };
        let side = EDGE >> widest;
        let per_page = (PAGE / side) * (PAGE / side);
        let half_texel = (1u32 << widest) as f32 * 0.5;
        let visible = clip.intersect(Rect::from_points(&corners).expand(1. / ppp));
        if !visible.is_positive() {
            return Ok(None);
        }
        let view_box = Rect::from_points(
            &[
                visible.left_top(),
                visible.right_top(),
                visible.right_bottom(),
                visible.left_bottom(),
            ]
            .map(|p| view.document(p)),
        )
        .expand(half_texel + 1. / scale);
        let low = [view_box.left(), view_box.top()].map(|v| (v.floor() as u32) / EDGE);
        let high = [
            (view_box.right().ceil() as u32).div_ceil(EDGE).min(grid[0]),
            (view_box.bottom().ceil() as u32)
                .div_ceil(EDGE)
                .min(grid[1]),
        ];
        if low[0] >= high[0] || low[1] >= high[1] {
            return Ok(None);
        }
        let mut planner = Planner {
            channels,
            doc,
            tree: &tree,
            view,
            visible,
            low,
            high,
            max_tiles: MAX_PAGES * per_page,
            root_tiles: output_pages * per_page,
            // A nonempty view must keep at least one output page. This
            // leaves at most (total pages - 1) for any one input stack.
            raw_limit: if navigating && output_pages < MAX_PAGES {
                Some((output_pages * RAW_PER_PAGE) as usize)
            } else { None },
            half_texel,
            ppp,
            area: Rect::NOTHING,
            total: 0,
        };
        let mut stacks = Stacks::viewport(low, high);
        planner.collect(None, 0, false, false, &mut stacks)?;
        if stacks.data.is_empty() {
            return Ok(None);
        }
        let mut tiles = stacks.data;
        if tiles.iter().any(|s| s.cost() > RAW_CAPACITY) {
            return Err(());
        }
        // Grid retirement also relies on this unique, row-major order.
        tiles.sort_unstable_by_key(|s| (s.coord[1], s.coord[0]));
        let paper = doc.paper.unwrap_or([0; 4]).map(|v| f32::from(v) / 65535.);
        Ok(Some(Self {
            area: planner.area,
            matte: None,
            grouped: tiles.iter().any(|s| s.grouped),
            view,
            size,
            grid,
            paper,
            tiles,
            level,
            budget: u64::MAX,
            lut: None,
            focus: None,
            index: AtomicUsize::new(usize::MAX),
        }))
    }
}

struct Planner<'a, 'b> {
    channels: Option<&'b mut dyn crate::ChannelSource>,
    doc: &'a Document,
    tree: &'a BTreeMap<Option<LayerId>, Vec<usize>>,
    view: View,
    visible: Rect,
    low: Coord,
    high: Coord,
    max_tiles: u32,
    root_tiles: u32,
    raw_limit: Option<usize>,
    half_texel: f32,
    ppp: f32,
    area: Rect,
    total: usize,
}

impl Planner<'_, '_> {
    fn collect(
        &mut self,
        parent: Option<LayerId>,
        depth: usize,
        replaying: bool,
        inherited: bool,
        stacks: &mut Stacks,
    ) -> Result<(), ()> {
        let doc = self.doc;
        let low = self.low;
        let high = self.high;
        // Only a new visible root coordinate permanently consumes output.
        // A later opaque leaf can replace its stack but cannot remove it.
        // Isolated child stacks may be much larger before parent clipping.
        // Allow an empty scene to succeed even at a zero-byte budget.
        let max_tiles = if depth == 0 { self.root_tiles } else { self.max_tiles };
        let mut base = 0;
        let tree = self.tree;
        let children = tree.get(&parent);
        let count = if tree.is_empty() {
            doc.layers.len()
        } else {
            children.map_or(0, Vec::len)
        };
        let first = if tree.is_empty() {
            stacks.flat_start(doc, low, high)
        } else { 0 };
        let (until, open) = std::mem::take(&mut stacks.exceptions);
        // Test at most one visible coordinate. Never infer a minimum
        // stack size from the number or extent of the document's layers.
        let start = first.max(until);
        let mut probe = self.raw_limit.filter(|&k| tree.is_empty() && count - start > k);
        for index in first..count {
            let order = children.map_or(index, |v| v[index]);
            let layer = &doc.layers[order];
            let vector=mousedraw_canvas::vector_mask::for_layer(doc,layer);
            if !layer.clip {
                base = order + 1;
            }
            let opacity = mul(layer.opacity, layer.fill_opacity);
            if !layer.visible || opacity == 0 {
                continue;
            }
            let soft = feather::Source::capture(layer,doc.dimensions());
            if layer.group {
                let pass = layer.passthrough && layer.blend == Blend::Normal;
                let replay = pass
                    && !layer.clip
                    && children
                        .and_then(|v| v.get(index + 1))
                        .is_some_and(|&i| doc.layers[i].clip);
                let masked = vector.is_some() || layer.mask.is_some() && layer.mask_enabled && layer.mask_density != 0;
                if pass && opacity == u16::MAX && !masked && !layer.clip && !replay {
                    // No parent depends on this group's isolated alpha. A new
                    // logical base still prevents its first clipped child
                    // from using the enclosing group's clipping chain.
                    self.collect(Some(layer.id), depth, replaying, inherited, stacks)?;
                    continue;
                }
                if depth >= MAX_GROUP_DEPTH || (replaying && replay) {
                    return Err(());
                }
                let mut sub = Stacks::default();
                self.collect(Some(layer.id), depth + 1, replaying || replay, pass, &mut sub)?;
                for child in sub.data {
                    let coord = child.coord;
                    let Some(stack) = stacks.at(coord, layer.clip, base, max_tiles, || true)?
                        else { continue; };
                    self.total += 2 + if replay { child.leaves.len() + 1 } else { 0 };
                    if self.total > MAX_SCENE_ENTRIES {
                        return Err(());
                    }
                    stack.base = base;
                    stack.grouped = true;
                    let flags = if pass { PASS } else { 0 };
                    stack.leaves.push(Leaf::marker(OPEN | flags));
                    if replay {
                        // A pass-through group can be the base of a clip.
                        // Its displayed colour includes the backdrop while
                        // its clipping alpha must exclude that backdrop.
                        stack.leaves.extend_from_slice(&child.leaves);
                        stack.leaves.push(Leaf::marker(SAVE));
                    }
                    stack.leaves.extend(child.leaves);
                    let mut close = Leaf::capture(soft.clone(), layer, coord, None, opacity,vector);
                    close.style.mode |= CLOSE | flags | if replay { REPLAY } else { 0 };
                    stack.leaves.push(close);
                }
                continue;
            }
            if let Some(program) = mousedraw_canvas::effect::compiled(layer) {
                // The sparse child stacks of a non-flattened pass-through
                // group do not contain the entire inherited backdrop.
                let alpha = !program.settings.alpha_curve.is_empty();
                // Unmasked normal adjustments use the exact fourth LUT column.
                // Partial coverage would need premultiplied 48-bit arithmetic.
                if inherited || (alpha && (opacity != u16::MAX || layer.clip
                    || layer.blend != Blend::Normal || vector.is_some()
                    || (layer.mask.is_some() && layer.mask_enabled && layer.mask_density != 0))) {
                    return Err(());
                }
                let mut channels = None;
                let code = match program.settings.command {
                    83 => 1,
                    90 if program.settings.values[0].fract() == 0.0
                        && (2.0..=255.0).contains(&program.settings.values[0]) => {
                        program.settings.values[0] as u16
                    }
                    78 | 79 | 84 | 85 | 90 => {
                        let source = self.channels.as_deref_mut().ok_or(())?;
                        channels = Some(if alpha { source.rgba_pages(layer) }
                            else { source.pages(layer) }.ok_or(())?);
                        if alpha { 257 } else { 256 }
                    }
                    _ => return Err(()),
                };
                // Adjustments never introduce alpha on transparent paper or
                // consult their stale compatibility raster. The clip base
                // follows the unmodified alpha of the underlying composite.
                for stack in &mut stacks.data {
                    if layer.clip && stack.base != base { continue; }
                    self.total += 1;
                    if self.total > MAX_SCENE_ENTRIES { return Err(()); }
                    let mut leaf = Leaf::capture(soft.clone(), layer, stack.coord, None, opacity, vector);
                    leaf.style.mode |= ADJUST;
                    leaf.style.adjustment = code;
                    leaf.channels = channels.clone();
                    stack.base = base;
                    stack.leaves.push(leaf);
                }
                continue;
            }
            if layer.pixels.is_empty() {
                continue;
            }
            // A complete normal replacement makes earlier siblings at
            // this coordinate immaterial, including their GPU identities.
            // The new base itself stays in the stack for subsequent clips.
            let replaces = Coverage::replacement(layer, || vector, || soft.is_some());
            let restricted = index < until;
            let holes = if restricted { &open[..] } else { &[] };
            let uncovered = holes.iter().filter_map(|&coord| {
                Some((coord, layer.pixels.tile(coord)?))
            });
            let region = layer.pixels.iter_rect(low, if restricted { low } else { high });
            for (coord, tile) in region.chain(uncovered) {
                let Some(stack) = stacks.at(coord, layer.clip, base, max_tiles, || {
                    let origin = pos2((coord[0] * EDGE) as f32, (coord[1] * EDGE) as f32);
                    let [width, height] = doc.tile_size(coord);
                    let r = Rect::from_min_size(origin, vec2(width as f32, height as f32));
                    // Include the halo for fractional zoom and rotation.
                    let bounds = self.view.screen(r.expand(self.half_texel))
                        .expand(1. / self.ppp).intersect(self.visible);
                    if !bounds.is_positive() { return false; }
                    self.area = self.area.union(bounds);
                    true
                })? else { continue; };
                if let Some(limit) = probe.take()
                    && raw_overflow(&doc.layers[start..], doc.active, coord, limit)
                {
                    return Err(());
                }
                if !stack.leaves.is_empty() && replaces.is_some_and(|c| c.covers(coord, tile)) {
                    self.total -= stack.leaves.len();
                    stack.leaves.clear();
                    stack.grouped = false;
                }
                self.total += 1;
                if self.total > MAX_SCENE_ENTRIES {
                    return Err(());
                }
                stack.base = base;
                let mut leaf=Leaf::capture(soft.clone(), layer, coord, Some(tile), opacity,vector);
                // Keep an editable tile resident to retain narrow first edits.
                leaf.inline=layer.id!=doc.active && leaf.constant_background();
                stack.leaves.push(leaf);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mousedraw_canvas::{Depth, Layer};

    fn plan(d: &Document, clip: Rect) -> Result<Option<Scene>, ()> {
        let r = Rect::from_min_size(Pos2::ZERO, vec2(d.width as f32, d.height as f32));
        Scene::plan(
            d,
            [
                r.left_top(),
                r.right_top(),
                r.right_bottom(),
                r.left_bottom(),
            ],
            clip,
            1.,
            false,
        )
    }

    #[test]
    fn live_adjustments_ignore_baked_pixels_and_decline_unsupported_backdrops() {
        use mousedraw_canvas::effect::OLD_ROW;
        let mut d = Document::new(256, 128, Depth::Sixteen).unwrap();
        let mut effect = Layer::empty(2, "adjustment");
        effect.metadata.insert(OLD_ROW.into(), r#"{"adjustment":{"id":"invert","values":[]}}"#.into());
        effect.pixels.row_mut(190, 0, 256)[0] = [65535; 4];
        d.layers.push(effect);
        assert!(plan(&d, Rect::EVERYTHING).unwrap().is_none());
        d.layers[0].pixels.row_mut(20, 0, 256)[0] = [51239; 4];
        let live = plan(&d, Rect::EVERYTHING).unwrap().unwrap();
        assert_eq!(live.tiles.len(), 1);
        assert_eq!(live.tiles[0].coord, [0, 0]);
        assert_eq!(live.tiles[0].leaves[1].style.adjustment, 1);
        let mut group = Layer::empty(3, "inherit");
        group.group = true;
        group.passthrough = true;
        group.opacity = 21299;
        d.layers[1].parent = Some(3);
        d.layers.push(group);
        assert!(plan(&d, Rect::EVERYTHING).is_err());
        d.layers[2].opacity = 65535;
        assert!(plan(&d, Rect::EVERYTHING).unwrap().is_some());
        d.layers[1].metadata.insert(OLD_ROW.into(), r#"{"adjustment":{"id":"vibrance","values":[22,12]}}"#.into());
        assert!(mousedraw_canvas::effect::compiled(&d.layers[1]).is_some());
        assert!(plan(&d, Rect::EVERYTHING).is_err());
        d.layers[1].visible = false;
        assert!(plan(&d, Rect::EVERYTHING).unwrap().is_some());
    }

    #[test]
    fn sparse_visibility_and_clipping_chain_breaks() {
        let mut d = Document::new(65536, 65536, Depth::Sixteen).unwrap();
        for x in [0, 128, 260, 65000] {
            d.active_mut().pixels.row_mut(x, 0, 65536)[0] = [65535; 4];
        }
        let mut spacer = Layer::empty(2, "sparse");
        spacer.pixels.row_mut(0, 0, 65536)[0] = [1; 4];
        d.layers.push(spacer);
        let mut clipped = Layer::empty(3, "clip");
        clipped.clip = true;
        for x in [0, 128] {
            clipped.pixels.row_mut(x, 0, 65536)[0] = [2; 4];
        }
        d.layers.push(clipped);
        let clip = Rect::from_min_max(pos2(0., 0.), pos2(128., 64.));
        let scene = plan(&d, clip).unwrap().unwrap();
        assert_eq!(scene.tiles.len(), 2);
        assert_eq!(scene.tiles[0].leaves.len(), 3);
        assert_eq!(scene.tiles[1].leaves.len(), 1);
        d.layers[1].visible = false;
        let scene = plan(&d, clip).unwrap().unwrap();
        assert_eq!(scene.tiles[0].leaves.len(), 1);
        d.layers[1].group = true;
        d.layers[1].parent = Some(2);
        assert!(plan(&d, clip).is_err());
    }

    #[test]
    fn pass_through_groups_fold_without_leaking_the_parent_clip_base() {
        let mut d = Document::new(256, 128, Depth::Sixteen).unwrap();
        d.active_mut().pixels.row_mut(0, 0, 256)[0] = [65535; 4];
        let mut parent = None;
        for id in 2..=14 {
            let mut group = Layer::empty(id, "pass");
            group.group = true;
            group.passthrough = true;
            group.parent = parent;
            parent = Some(id);
            d.layers.push(group);
        }
        let mut child = d.active_layer().clone();
        child.id = 15;
        child.parent = parent;
        child.clip = true;
        d.layers.push(child);
        let scene = plan(&d, Rect::EVERYTHING).unwrap().unwrap();
        assert!(!scene.grouped);
        assert_eq!(scene.tiles[0].leaves.len(), 1);
        d.layers.last_mut().unwrap().clip = false;
        let scene = plan(&d, Rect::EVERYTHING).unwrap().unwrap();
        assert!(!scene.grouped);
        assert_eq!(scene.tiles[0].leaves.len(), 2);
        for layer in &mut d.layers[1..=MAX_GROUP_DEPTH] {
            layer.passthrough = false;
        }
        let scene = plan(&d, Rect::EVERYTHING).unwrap().unwrap();
        assert!(scene.grouped);
        assert_eq!(scene.tiles[0].leaves.len(), 2 + MAX_GROUP_DEPTH * 2);
        d.layers[MAX_GROUP_DEPTH + 1].passthrough = false;
        assert!(plan(&d, Rect::EVERYTHING).is_err());
    }

    #[test]
    fn nested_pass_through_clip_bases_fall_back_before_gpu_submission() {
        let mut d = Document::new(256, 128, Depth::Sixteen).unwrap();
        d.active_mut().pixels.row_mut(0, 0, 256)[0] = [65535; 4];
        let mut outer = Layer::empty(2, "outer");
        outer.group = true;
        outer.passthrough = true;
        let mut inner = outer.clone();
        inner.id = 3;
        inner.parent = Some(2);
        d.active_mut().parent = Some(3);
        let mut clip = d.active_layer().clone();
        clip.id = 4;
        clip.parent = None;
        clip.clip = true;
        let mut nested = clip.clone();
        nested.id = 5;
        nested.parent = Some(2);
        d.layers.extend([outer, inner, clip]);
        let scene = plan(&d, Rect::EVERYTHING).unwrap().unwrap();
        assert_eq!(
            scene.tiles[0]
                .leaves
                .iter()
                .filter(|l| l.style.mode == SAVE)
                .count(),
            1
        );
        d.layers.push(nested);
        assert!(plan(&d, Rect::EVERYTHING).is_err());
    }
}

#[cfg(test)]
mod pressure;
#[cfg(test)]
pub(crate) mod viewport;
