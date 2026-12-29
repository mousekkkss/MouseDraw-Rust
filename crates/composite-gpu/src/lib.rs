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
    if lut.as_ref().is_some_and(|v|v.len()!=proof::CELLS) {return false;}
    match scene::Scene::plan(
        doc,
        corners,
        painter.clip_rect(),
        painter.ctx().pixels_per_point(),
    ) {
        Ok(Some(mut scene)) => {
            scene.budget = budget_bytes;
            scene.lut = lut;
            scene.focus = focus
                .filter(|v| v.is_finite())
                .map(|v| scene.view.document(v));
            if gpu::pages(&scene).is_none() {
                return false;
            }
            painter.add(egui_wgpu::Callback::new_paint_callback(scene.area, scene));
            true
        }
        Ok(None) => true,
        Err(()) => false,
    }
}
