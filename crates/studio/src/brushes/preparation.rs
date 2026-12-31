//! The selected brush can use spare capacity before its first impression.
//! This never feeds a rendering decision. Every cache hit still goes through
//! the ink engine's full resource identity and curve checks.
use super::{Brush, Depth, Desk, TipShape, Tool};
use mousedraw_ink::PaperKind;
use mousedraw_workset::Ticket;

const LIMIT: usize = 6 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq)]
struct Hint {
    tool: Tool,
    depth: Depth,
    size: u32,
    hardness: u32,
    shape: TipShape,
    second: Option<(TipShape, u32, u32)>,
    paper: Option<PaperKind>,
    profile: bool,
}

impl Hint {
    fn selected(b: &Brush, tool: Tool, depth: Depth) -> Option<Self> {
        if b.has_ribbon() || b.controls.closed_fill ||
            !(b.has_procedural() || b.has_head_profile() || b.prepared_paper_required())
        {
            return None;
        }
        Some(Self {
            tool, depth, size: b.size.to_bits(), hardness: b.hardness.to_bits(),
            shape: b.shape,
            second: b.dual.as_ref().map(|d| (d.shape, d.scale.to_bits(), d.hardness.to_bits())),
            paper: b.controls.paper_recipe.as_ref().and_then(|r| r.source),
            profile: b.has_head_profile(),
        })
    }
}

#[derive(Default)]
pub(super) struct Selection {
    current: Option<Hint>,
    task: Option<Ticket<()>>,
}

impl Desk {
    pub(crate) fn stop_brush_preparation(&mut self) {
        // A real contact owns the stroke now. Dropping a ticket removes an
        // unstarted request or stops the next stage of a running one.
        self.catalogue.preparation.task = None;
    }

    pub(crate) fn prepare_selected_brush(&mut self) {
        if self.gallery.open || self.low_memory() || self.thermal.is_some_and(|v| v >= 2)
            || self.resources.adaptive.busy() {
            self.catalogue.preparation = Selection::default();
            return;
        }
        if self.input.contact.is_some() || self.editor.drawing() || self.paint.busy() {
            self.stop_brush_preparation();
            return;
        }
        if self.input.ui.is_some() || self.input.resize.is_some() {
            return;
        }
        let task = &mut self.catalogue.preparation.task;
        if task.as_mut().is_some_and(|t| t.try_take().is_some()) { *task = None; }
        let tool = self.tool;
        let depth = self.editor.doc().depth;
        let hint = Hint::selected(self.brush(), tool, depth);
        if hint == self.catalogue.preparation.current { return; }
        // Dropping an older ticket cancels its queued work. The live brush
        // and any active stroke never wait for or take ownership of a result.
        self.catalogue.preparation = Selection { current: hint, task: None };
        if hint.is_none() { return; }
        let work = self.brush().procedural_bytes();
        if !(1..=LIMIT).contains(&work) { return; }
        let Ok(pool) = self.resources.queue() else { return; };
        let brush = self.brush().clone();
        self.catalogue.preparation.task = pool.prepare_if_spare(work, move |ctx| {
            let copy = brush.normalized().at_contact(tool, depth == Depth::Sixteen);
            copy.warm_materials(|| ctx.checkpoint().is_ok());
            Ok(())
        }).ok();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Source;
    use mousedraw_ink::{PaperRecipe, Program};

    fn select() -> Desk {
        let mut d = Desk::new(std::path::PathBuf::new(), true, None);
        d.size = [1280, 800];
        d.gallery.open = false;
        let b = d.brush_mut();
        b.shape = Program::StreakMarker.shape();
        b.size = 37.375;
        b.texture_strength = 0.6;
        b.controls.paper_recipe = Some(PaperRecipe {
            source: Some(PaperKind::Fibre), ..Default::default()
        });
        d
    }

    #[test]
    fn idle_preparation_never_changes_the_active_brush_or_paints_a_point() {
        let mut d = select();
        let before = d.brush().clone();
        let revision = d.editor.revision();
        d.prepare_selected_brush();
        d.catalogue.preparation.task.take().unwrap().join().unwrap();
        d.prepare_selected_brush();
        assert!(d.catalogue.preparation.task.is_none());
        assert_eq!(d.brush(), &before);
        assert_eq!(d.editor.revision(), revision);
        assert_eq!(d.paint.committed, 0);
        assert!(d.brush().tip.is_none() && d.brush().texture.is_none());
        d.brush_mut().size = 66.;
        d.prepare_selected_brush();
        assert!(d.catalogue.preparation.task.is_some());
        d.thermal = Some(2);
        d.prepare_selected_brush();
        assert!(d.catalogue.preparation.task.is_none());
    }

    #[test]
    fn selection_frame_prepares_before_the_ui_throttle_is_released() {
        use std::time::{Duration, Instant};
        let mut d = select();
        let pool = mousedraw_workset::Scheduler::new(3, 16, 256 << 20).unwrap();
        d.resources.pool = Ok(pool.clone());
        d.timing.control();
        let _ = d.run(Duration::from_millis(16));
        assert!(pool.stats().drawing);
        let mut task = d.catalogue.preparation.task.take().unwrap();
        let started = Instant::now();
        loop {
            if let Some(result) = task.try_take() {
                result.unwrap();
                break;
            }
            assert!(started.elapsed() < Duration::from_secs(5), "UI throttle blocked the selected brush");
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(pool.stats().drawing);
        assert_eq!(d.paint.committed, 0);
    }

    #[test]
    fn contact_releases_queued_preparation_without_waiting_for_cooldown() {
        let mut d = select();
        let pool = mousedraw_workset::Scheduler::new(1, 8, 32 << 20).unwrap();
        pool.set_drawing(true);
        d.resources.pool = Ok(pool.clone());
        d.prepare_selected_brush();
        assert_eq!(pool.stats().queued, 1);
        d.input.contact = Some((Source::Pen, 41));
        d.prepare_selected_brush();
        assert_eq!(pool.stats().queued, 0);
        assert_eq!(pool.stats().cancelled, 1);
    }

    #[test]
    fn a_drag_or_contact_does_not_start_or_accumulate_mask_requests() {
        let mut d = select();
        d.input.contact = Some((Source::Pen, 41));
        d.prepare_selected_brush();
        assert!(d.catalogue.preparation.task.is_none());
        d.input.contact = None;
        d.input.ui = Some((Source::Finger, 12, egui::PointerButton::Primary));
        for size in 64..192 {
            d.brush_mut().size = size as f32;
            d.prepare_selected_brush();
            assert!(d.catalogue.preparation.task.is_none());
        }
        d.input.ui = None;
        d.prepare_selected_brush();
        let key = d.catalogue.preparation.current.unwrap();
        assert_eq!(key.size, 191_f32.to_bits());
        d.gallery.open = true;
        d.prepare_selected_brush();
        assert!(d.catalogue.preparation.task.is_none());
    }
}
