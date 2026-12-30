//! Dragging an active gradient edits the layer opacity. The paint defaults
//! remain separate and the full-resolution layer is not rasterized again.
use super::*;

impl Gradient {
    pub(super) fn rail_preview(&mut self, d: &Desk, value: Option<u16>) {
        if self.rail == value { return; }
        let first = self.rail.is_none();
        self.rail = value;
        if let (Some(alpha), Some(h)) = (value, &self.handles)
            && h.target.matches(d) && !self.captured() && !self.modal() && !d.edits.modal()
        {
            if first && (d.selected_layers().len() != 1 || h.recipe.check(d.editor.doc()).is_err()) {
                self.rail = None;
                return;
            }
            // The existing overlay coalesces all moves in this frame and
            // only keeps one pending request behind the worker.
            let mut model = h.recipe.clone();
            model.opacity = alpha;
            self.overlay.request(d, model, None);
        } else {
            self.rail = None;
            self.overlay.clear();
        }
    }
}

impl Desk {
    pub(crate) fn gradient_rail_target(&self) -> Option<(u64, u64)> {
        let g = &self.gradient;
        let h = g.handles.as_ref()?;
        (g.active_layer(self) && h.target.matches(self))
            .then(|| (self.editor.doc().active, self.editor.revision()))
    }

    pub(crate) fn set_gradient_rail(&mut self, value: u16, target: Option<(u64, u64)>) {
        if target != self.gradient_rail_target() || self.gradient.modal()
            || self.gradient.captured() || self.edits.modal() || self.creative_filling()
        { return; }
        if target.is_none() {
            self.gradient.settings.opacity = value;
            return;
        }
        if self.gradient.rail.take().is_some() { self.gradient.overlay.clear(); }
        let Some(h) = &self.gradient.handles else { return; };
        if self.selected_layers().len() != 1 {
            self.message = "请只选中一个渐变图层".into();
            return;
        }
        if let Err(e) = h.recipe.check(self.editor.doc()) {
            self.message = e;
            return;
        }
        if self.editor.doc().active_layer().opacity == value { return; }
        if let Err(e) = self.editor.edit("渐变图层不透明度", |doc| {
            doc.active_mut().opacity = value;
            Ok(())
        }) {
            self.message = e;
        } else {
            // A second numeric key can arrive before the following frame.
            let fresh = Target::new(self);
            if let Some(h) = &mut self.gradient.handles {
                h.target = fresh;
                h.recipe.opacity = value;
            }
        }
        self.context.request_repaint();
    }
}
