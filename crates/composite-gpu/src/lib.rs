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

pub use gpu::{install, stats, trim};
pub use proof::{Lut, proof};

use egui::{Painter, Pos2};
use mousedraw_canvas::Document;

/// Statistics from the most recent preparation of the first callback.
/// Upload counters exclude uniforms, draw metadata and sparse address tables.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Stats {
    pub visible_tiles: u32,
    pub composited_tiles: u32,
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
    paint_frame(painter, doc, corners, budget_bytes, focus, lut, None)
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
        paint_frame(painter, doc, corners, budget_bytes, focus, lut, Some(self))
    }
}

fn paint_frame(
    painter: &Painter,
    doc: &Document,
    corners: [Pos2; 4],
    budget_bytes: u64,
    focus: Option<Pos2>,
    lut: Option<Lut>,
    navigating: Option<&mut Navigation>,
) -> bool {
    if lut.as_ref().is_some_and(|v|v.len()!=proof::CELLS) {return false;}
    let ppp = painter.ctx().pixels_per_point();
    match scene::Scene::plan(
        doc,
        corners,
        painter.clip_rect(),
        ppp,
        navigating.is_some(),
    ) {
        Ok(Some(mut scene)) => {
            scene.budget = budget_bytes;
            scene.lut = lut;
            scene.focus = focus
                .filter(|v| v.is_finite())
                .map(|v| scene.view.document(v));
            let fits = match navigating {
                Some(nav) => nav.fit(&mut scene, ppp),
                None => gpu::pages(&scene).is_some(),
            };
            if !fits {
                return false;
            }
            painter.add(egui_wgpu::Callback::new_paint_callback(scene.area, scene));
            true
        }
        Ok(None) => true,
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
