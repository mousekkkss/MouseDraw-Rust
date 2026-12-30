//! Keep raw hover axes so a viewport change can reproject them without
//! advancing the ink sampler or moving the authoritative stroke.
use super::{Barrel, Desk, Phase, Pointer, Pos2, Source, Tool, slot};
use mousedraw_ink::DabShape;

impl Desk {
    pub(super) fn tool_for_pointer(&self, p: Pointer) -> Tool {
        let primary = p.source == Source::Pen && p.buttons & 2 != 0;
        if p.source == Source::Eraser || p.buttons & 8 != 0
            || primary && self.controls.barrel == Barrel::Erase
        {
            Tool::Eraser
        } else if primary && self.controls.barrel == Barrel::Smudge {
            Tool::Smudge
        } else {
            self.tool
        }
    }

    pub(super) fn track_nib(&mut self, p: Pointer) {
        if self.input.contact.is_some_and(|owner| owner != (p.source, p.id)) { return; }
        if p.source == Source::Finger {
            // A delayed finger tail after a resize, cancellation or return
            // to the foreground must not clear a newer stylus projection.
            if p.phase != Phase::Down { return; }
            self.input.hover = None;
        }
        let pen = matches!(p.source, Source::Pen | Source::Eraser);
        self.input.hovering_pen = pen && p.phase == Phase::Hover;
        self.input.nib = if pen && !matches!(p.phase, Phase::Cancel | Phase::Leave) {
            // A barrel release halfway across an eraser stroke must not
            // change the diameter until the next actual contact or hover.
            let tool = if self.input.contact.is_some() {
                self.input.nib.map_or_else(|| self.tool_for_pointer(p), |(_, tool)| tool)
            } else {
                self.tool_for_pointer(p)
            };
            Some((p, tool))
        } else {
            None
        };
    }

    pub(crate) fn screen_tip(&self, pos: Pos2) -> ([f32; 2], f32, DabShape) {
        let zoom = self.view.zoom;
        let Some((p, held)) = self.input.nib else {
            return ([(self.brush().size * zoom * 0.5).max(2.); 2], 0., DabShape::Round);
        };
        let tool = if p.phase == Phase::Hover { self.tool_for_pointer(p) } else { held };
        let brush = &self.brushes[slot(tool)];
        // Preserve the workbench's steady round diameter guide while
        // painting. Only hover gets the projected, shaped tip preview.
        if !self.input.hovering_pen {
            return ([(brush.size * zoom * 0.5).max(2.); 2], 0., DabShape::Round);
        }
        let (radii, angle, shape) = brush.tip_outline(self.point(p, pos));
        let rotation = self.view.radians + if self.view.mirror { -angle } else { angle };
        (radii.map(|v| (v * zoom).max(2.)), rotation, shape)
    }
}

#[cfg(test)]
mod tests;
