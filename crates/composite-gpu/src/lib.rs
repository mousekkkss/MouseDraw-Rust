//! Non-destructive, sparse RGBA16 layer projection for the native canvas.
//!
//! One egui callback covers the visible part of a document. Adjacent source
//! tiles meet through the same address table, even if the underlying GPU
//! atlas slots live on different pages. Source and projection pages are
//! independently reusable. CPU tiles remain authoritative for editing,
//! undo, picking and export.
//!
//! Install on every new single-sample egui renderer. Call [paint] after the
//! paper and before the live brush or cursor. Use the CPU renderer if either
//! operation returns false. A device reset does not invalidate the document.
#![forbid(unsafe_code)]

mod cache;
mod gpu;
mod proof;
mod scene;

pub use gpu::{install, stats, take_prepared, trim};
pub use proof::{Lut, proof};

use egui::{Painter, Pos2};
use mousedraw_canvas::{Document, Layer, Tile};
use std::sync::Arc;

/// Four immutable 128 x 128 RGBA16 pages represent the complete input domain.
/// For a given input code the first three words hold its R, G and B outputs.
/// The atlas addresses are emitted with the draw, never stored in a document.
pub type ChannelPages = [Arc<Tile>; 4];

/// A missing table falls back to an exact CPU projection for the whole frame.
/// Callers can schedule construction without blocking an input or GPU thread.
pub trait ChannelSource {
    fn pages(&mut self, layer: &Layer) -> Option<Arc<ChannelPages>>;
    /// Channels are independent. The A column must map every nonzero
    /// alpha code, not the conventional opaque placeholder of RGB tables.
    fn rgba_pages(&mut self, _layer: &Layer) -> Option<Arc<ChannelPages>> { None }
}

/// Statistics from the most recent preparation of the first callback.
/// Upload counters exclude uniforms, draw metadata and sparse address tables.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Stats {
    pub visible_tiles: u32,
    pub composited_tiles: u32,
    /// Native samples covered by recomposition, including complete reduction cells.
    pub composited_pixels: u64,
    pub reused_tiles: u32,
    pub uploaded_tiles: u32,
    pub uploaded_lut_bytes: u32,
    pub upload_bytes: u64,
    pub atlas_bytes: u64,
    pub resident_bytes: u64,
    pub first_dirty_tile: Option<[u32; 2]>,
    pub batches: u32,
    pub level: u32,
}

/// Schedule a projection. Corners are document TL, TR, BR and BL in logical
/// egui points, transformed by the view. Rotation and reflection are allowed.
/// Full pass-through groups can be folded into the parent stack. Up to eight
/// isolated, masked or faded group frames can be nested. A pass-through group
/// used as the base for clipping needs a second traversal over transparency.
/// Nested such traversals, deeper stacks and excessive resource demand return
/// false without adding a callback, so the entire view can render on CPU.
#[must_use]
pub fn paint(painter: &Painter, doc: &Document, corners: [Pos2; 4]) -> bool {
    paint_budgeted(painter, doc, corners, 192 * 1024 * 1024, None)
}

/// As [paint], with a per-canvas projection budget and optional pointer
/// focus in logical screen points. Count source pages, display pages, the
/// overview scratch page, address and metadata tables, instance and uniform
/// buffers. Pipelining and driver-specific allocation overhead are external.
/// If a complete frame cannot fit, no partial GPU projection is scheduled.
#[must_use]
pub fn paint_budgeted(
    painter: &Painter,
    doc: &Document,
    corners: [Pos2; 4],
    budget_bytes: u64,
    focus: Option<Pos2>,
) -> bool {
    paint_proof(painter, doc, corners, budget_bytes, focus, None)
}

/// Apply a cached 33³ RGB lattice only at presentation time. The atlas and
/// all edits retain the document's original precision and color space.
#[must_use]
pub fn paint_proof(
    painter: &Painter,
    doc: &Document,
    corners: [Pos2; 4],
    budget_bytes: u64,
    focus: Option<Pos2>,
    lut: Option<Lut>,
) -> bool {
    paint_frame(painter, doc, corners, budget_bytes, focus, lut, Presentation::default())
}

/// A transient view of a selected subset over the ordinary projection.
/// Only the fragment pass uses this information. The atlas still stores
/// the original RGBA16 result, including transparent pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LayerMatte {
    pub fade: u8,
    pub touch: bool,
}

impl LayerMatte {
    pub fn opacity(self) -> f32 {
        f32::from(self.fade.min(100)) / 100.
    }

    /// Canvas-space 16 px checks on desktop. Blend the two check colors
    /// when a check would occupy less than a single physical pixel.
    pub fn backdrop(self, x: u32, y: u32, level: u32) -> [u16; 4] {
        let rgb = if self.touch || level > 3 {
            [239u16, 239, 241]
        } else if ((x ^ y) & 8) == 0 {
            [243, 243, 244]
        } else {
            [235, 235, 238]
        };
        [rgb[0] * 257, rgb[1] * 257, rgb[2] * 257, u16::MAX]
    }

    /// Return false for an empty overlay so the caller can draw a single
    /// backdrop mesh without allocating even one atlas page.
    #[must_use]
    pub fn paint(
        self, painter: &Painter, doc: &Document, corners: [Pos2; 4],
        budget_bytes: u64, lut: Option<Lut>, navigation: Option<&mut Navigation>,
    ) -> bool {
        self.fade == 0 || paint_frame(
            painter, doc, corners, budget_bytes, None, lut,
            Presentation { navigation, matte: Some(self), channels: None },
        )
    }
}

#[derive(Default)]
pub struct Presentation<'a> {
    pub navigation: Option<&'a mut Navigation>,
    pub matte: Option<LayerMatte>,
    pub channels: Option<&'a mut dyn ChannelSource>,
}

/// A single live viewport's navigation preview. The caller must return to
/// paint_proof for a stationary frame. Document pixels, proof and editing
/// stay at full precision regardless of this transient atlas choice.
#[derive(Default)]
pub struct Navigation {
    last: Option<u32>,
}

impl Navigation {
    fn coarsest(level: u32) -> u32 { (level + 2).min(7) }

    fn fit(&mut self, scene: &mut scene::Scene, ppp: f32) -> bool {
        let native = scene.level;
        let end = Self::coarsest(native);
        let scale = scene.view.dx.length().max(scene.view.dy.length()) * ppp;
        // A pinch that reverses just across a level boundary should reuse
        // the current atlas until magnification is clearly noticeable.
        if let Some(prior) = self.last
            && prior == native + 1
            && scale * (1_u32 << prior) as f32 <= 1.18
        {
            scene.level = prior;
        }
        while gpu::pages(scene).is_none() {
            if scene.level >= end { return false; }
            scene.level += 1;
        }
        self.last = Some(scene.level);
        true
    }

    /// Schedule a complete, budgeted projection while panning or pinching.
    /// Returns false without scheduling a partial frame if unsupported.
    #[must_use]
    pub fn paint(
        &mut self,
        painter: &Painter,
        doc: &Document,
        corners: [Pos2; 4],
        budget_bytes: u64,
        focus: Option<Pos2>,
        lut: Option<Lut>,
    ) -> bool {
        paint_frame(painter, doc, corners, budget_bytes, focus, lut,
                    Presentation { navigation: Some(self), matte: None, channels: None })
    }
}

#[must_use]
pub fn paint_frame(
    painter: &Painter,
    doc: &Document,
    corners: [Pos2; 4],
    budget_bytes: u64,
    focus: Option<Pos2>,
    lut: Option<Lut>,
    pass: Presentation<'_>,
) -> bool {
    if pass.matte.is_some_and(|m| m.fade == 0) { return true; }
    if lut.as_ref().is_some_and(|v|v.len()!=proof::CELLS) {return false;}
    let ppp = painter.ctx().pixels_per_point();
    match scene::Scene::plan_bounded(
        doc,
        corners,
        painter.clip_rect(),
        ppp,
        pass.navigation.is_some(),
        pass.channels,
        gpu::output_ceiling(budget_bytes, lut.is_some()),
    ) {
        Ok(Some(mut scene)) => {
            scene.budget = budget_bytes;
            scene.lut = lut;
            // An isolated subset can be sparse or partially outside the
            // viewport. Its backdrop must still cover the entire page.
            if pass.matte.is_some() {
                scene.area = painter.clip_rect().intersect(egui::Rect::from_points(&corners).expand(1. / ppp));
                scene.matte = pass.matte;
            }
            scene.focus = focus
                .filter(|v| v.is_finite())
                .map(|v| scene.view.document(v));
            let fits = match pass.navigation {
                Some(nav) => nav.fit(&mut scene, ppp),
                None => gpu::pages(&scene).is_some(),
            };
            if !fits {
                return false;
            }
            #[cfg(test)]
            scene::viewport::queued(&scene);
            painter.add(egui_wgpu::Callback::new_paint_callback(scene.area, scene));
            true
        }
        Ok(None) => pass.matte.is_none(),
        Err(()) => false,
    }
}

#[cfg(test)]
mod navigation_tests {
    use super::*;
    use egui::{Rect,pos2};
    use mousedraw_canvas::{Depth,Tile,EDGE};
    use std::sync::Arc;

    fn filled(n:u32) -> Document {
        let mut doc=Document::new(n*EDGE,n*EDGE,Depth::Sixteen).unwrap();
        let tile=Arc::new(Tile::from_pixels(vec![[u16::MAX;4];(EDGE*EDGE)as usize]).unwrap());
        let layer=doc.active_mut();
        for y in 0..n{
            for x in 0..n { layer.pixels.set([x,y],Some(tile.clone())); }
        }
        doc
    }
    fn plan(doc:&Document,scale:f32,mib:u64,moving:bool) -> scene::Scene {
        let w=doc.width as f32*scale;
        let corners=[Pos2::ZERO,pos2(w,0.),pos2(w,w),pos2(0.,w)];
        let mut scene=scene::Scene::plan(doc,corners,Rect::EVERYTHING,1.,moving).unwrap().unwrap();
        scene.budget=mib<<20;
        scene
    }

    #[test]
    fn pinching_across_half_scale_reuses_the_output_but_never_changes_a_static_request() {
        let doc=filled(32);
        let mut nav=Navigation::default();
        let mut cache=cache::OutputCache::default();
        for (i,scale) in [0.51,0.49,0.502,0.497,0.51].into_iter().enumerate(){
            let mut scene=plan(&doc,scale,96,true);
            assert!(nav.fit(&mut scene,1.));
            assert_eq!(scene.level,1);
            assert_eq!(cache.update(&scene,1024).dirty.len(),if i==0{1024}else{0});
        }
        let exact=plan(&doc,0.51,96,false);
        assert_eq!(exact.level,0);
        assert!(gpu::pages(&exact).is_none());
        let mut richer=plan(&doc,0.51,256,true);
        assert!(nav.fit(&mut richer,1.));
        assert_eq!(richer.level,1);
        let mut close=plan(&doc,0.62,256,true);
        assert!(nav.fit(&mut close,1.));
        assert_eq!(close.level,0);
        assert_eq!(cache.update(&close,1024).dirty.len(),1024);
    }
    #[test]
    fn matte_amount_and_backdrop_do_not_change_tile_identity() {
        let doc=filled(2);
        let mut scene=plan(&doc,1.,24,false);
        let mut cache=cache::OutputCache::default();
        assert_eq!(cache.update(&scene,16).dirty.len(),4);
        for fade in [0,17,68,100,250] {
            let matte=LayerMatte { fade, touch:false };
            scene.matte=Some(matte);
            assert!(cache.update(&scene,16).dirty.is_empty());
            assert_eq!(matte.opacity(),f32::from(fade.min(100))/100.);
            assert_eq!(matte.backdrop(7,7,0),matte.backdrop(15,15,0));
            assert_ne!(matte.backdrop(127,7,0),matte.backdrop(128,7,0));
            let touch=LayerMatte { touch:true,..matte };
            assert_eq!(matte.backdrop(10,7,4),touch.backdrop(127,215,0));
        }
        scene.matte=None;
        assert!(cache.update(&scene,16).dirty.is_empty());
    }

    #[test]
    fn a_large_low_memory_pinch_has_a_hard_quality_and_memory_limit() {
        let doc=filled(34);
        let mut nav=Navigation::default();
        let mut scene=plan(&doc,0.55,24,true);
        assert_eq!(scene.level,0);
        assert!(gpu::pages(&scene).is_none());
        assert!(nav.fit(&mut scene,1.));
        assert_eq!(scene.level,2);
        assert_eq!(scene.tiles.len(),34*34);
        assert!(gpu::pages(&scene).is_some());
        let mut too_small=plan(&doc,0.55,2,true);
        assert!(!nav.fit(&mut too_small,1.));
        assert!(too_small.level<=2);
    }
}
