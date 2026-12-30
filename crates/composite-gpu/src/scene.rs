//! Snapshot only the visible leaves. A small viewport probes the tile map
//! directly, whereas a full-page overview visits sparse entries instead.
use egui::{Pos2, Rect, Vec2, pos2, vec2};
use mousedraw_canvas::{Blend, Coord, Document, EDGE, Layer, LayerId, Tile, feather, mul};
use std::{
    collections::BTreeMap,
    sync::{Arc, Weak, atomic::AtomicUsize},
};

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
    mask: Option<Weak<Tile>>,
    soft: Option<Box<feather::Stamp>>,
    vector: Option<Weak<Tile>>,
    style: Style,
}

impl Identity {
    pub fn matches(&self, leaf: &Leaf) -> bool {
        self.style == leaf.style
            && self.channels.as_ref().map(Weak::as_ptr) == leaf.channels.as_ref().map(Arc::as_ptr)
            && self.color.as_ref().map(Weak::as_ptr) == leaf.color.as_ref().map(Arc::as_ptr)
            && self.mask.as_ref().map(Weak::as_ptr) == leaf.mask.as_ref().map(Arc::as_ptr)
            && self.vector.as_ref().map(Weak::as_ptr) == leaf.vector.as_ref().map(Arc::as_ptr)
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
            channels: None,
            color: tile.cloned(),
            mask: mask.filter(|_|soft.is_none()).and_then(|raw|raw.tile(coord)).cloned(),
            soft,
            vector: vector.and_then(|(plane,_)|plane.tile(coord)).cloned(),
            style,
        }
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

    pub fn plan_with_channels(
        doc: &Document,
        corners: [Pos2; 4],
        clip: Rect,
        ppp: f32,
        navigating: bool,
        channels: Option<&mut dyn crate::ChannelSource>,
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
        let max_tiles = MAX_PAGES * (PAGE / side) * (PAGE / side);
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
            max_tiles,
            half_texel,
            ppp,
            area: Rect::NOTHING,
            total: 0,
        };
        let mut stacks = BTreeMap::<Coord, Stack>::new();
        planner.collect(None, 0, false, false, &mut stacks)?;
        if stacks.is_empty() {
            return Ok(None);
        }
        let mut tiles: Vec<_> = stacks.into_values().collect();
        if tiles.iter().any(|s| s.cost() > RAW_CAPACITY) {
            return Err(());
        }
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
        stacks: &mut BTreeMap<Coord, Stack>,
    ) -> Result<(), ()> {
        let doc = self.doc;
        let low = self.low;
        let high = self.high;
        let probes = (high[0] - low[0]) * (high[1] - low[1]);
        let mut base = 0;
        let tree = self.tree;
        let children = tree.get(&parent);
        let count = if tree.is_empty() {
            doc.layers.len()
        } else {
            children.map_or(0, Vec::len)
        };
        for index in 0..count {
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
                let mut sub = BTreeMap::new();
                self.collect(Some(layer.id), depth + 1, replaying || replay, pass, &mut sub)?;
                for (coord, child) in sub {
                    if layer.clip && stacks.get(&coord).is_none_or(|s| s.base != base) {
                        continue;
                    }
                    self.total += 2 + if replay { child.leaves.len() + 1 } else { 0 };
                    if self.total > MAX_SCENE_ENTRIES {
                        return Err(());
                    }
                    if !stacks.contains_key(&coord) && stacks.len() as u32 >= self.max_tiles {
                        return Err(());
                    }
                    let stack = stacks.entry(coord).or_insert_with(|| Stack {
                        coord,
                        leaves: Vec::new(),
                        base,
                        grouped: true,
                    });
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
                for stack in stacks.values_mut() {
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
            let mut visit = |coord: Coord, tile: &Arc<Tile>| -> Result<(), ()> {
                if coord[0] < low[0]
                    || coord[0] >= high[0]
                    || coord[1] < low[1]
                    || coord[1] >= high[1]
                {
                    return Ok(());
                }
                if layer.clip && stacks.get(&coord).is_none_or(|stack| stack.base != base) {
                    return Ok(());
                }
                if !stacks.contains_key(&coord) {
                    let origin = pos2((coord[0] * EDGE) as f32, (coord[1] * EDGE) as f32);
                    let [width, height] = doc.tile_size(coord);
                    let r = Rect::from_min_size(origin, vec2(width as f32, height as f32));
                    // The half-texel halo includes neighbouring tiles needed
                    // for fractional zoom, including rotated screen edges.
                    let bounds = self
                        .view
                        .screen(r.expand(self.half_texel))
                        .expand(1. / self.ppp)
                        .intersect(self.visible);
                    if !bounds.is_positive() {
                        return Ok(());
                    }
                    if stacks.len() as u32 >= self.max_tiles {
                        return Err(());
                    }
                    self.area = self.area.union(bounds);
                }
                self.total += 1;
                if self.total > MAX_SCENE_ENTRIES {
                    return Err(());
                }
                let stack = stacks.entry(coord).or_insert_with(|| Stack {
                    coord,
                    leaves: Vec::new(),
                    base,
                    grouped: false,
                });
                stack.base = base;
                stack
                    .leaves
                    .push(Leaf::capture(soft.clone(), layer, coord, Some(tile), opacity,vector));
                Ok(())
            };
            if probes <= 1024 && probes as usize <= layer.pixels.len() * 3 {
                for y in low[1]..high[1] {
                    for x in low[0]..high[0] {
                        if let Some(tile) = layer.pixels.tile([x, y]) {
                            visit([x, y], tile)?;
                        }
                    }
                }
            } else {
                for (coord, tile) in layer.pixels.iter() {
                    visit(coord, tile)?;
                }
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
