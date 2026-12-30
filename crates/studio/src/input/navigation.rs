//! Manual viewport and brush controls own their pointer through release,
//! even if it crosses a panel. A second touch can join a finger pan.
use super::{Desk, Gesture, Phase, Pointer, Pos2, Source, Tool, slot};

/// Keep Alt+right-drag out of autosaved brush settings until button-up.
pub(crate) struct BrushResize {
    owner: (Source, u64),
    project: u64,
    tool: Tool,
    preset: String,
    initial: (f32, f32),
    moved: bool,
    pub(crate) at: Pos2,
    pub(crate) size: f32,
    pub(crate) hardness: f32,
}

impl BrushResize {
    fn valid_for(&self, d: &Desk) -> bool {
        self.project == d.projects.current.key && self.tool == d.tool
            && self.preset == d.catalogue.choices.active[slot(d.tool)]
            && self.initial == (d.brush().size, d.brush().hardness)
    }
}

impl Desk {
    pub(super) fn begin_resize(&mut self, p: Pointer, at: Pos2) {
        let (size, hardness) = (self.brush().size, self.brush().hardness);
        self.input.resize = Some(BrushResize {
            owner: (p.source, p.id),
            project: self.projects.current.key,
            tool: self.tool,
            preset: self.catalogue.choices.active[slot(self.tool)].clone(),
            initial: (size, hardness),
            moved: false,
            at, size, hardness,
        });
    }

    pub(super) fn begin_pan(&mut self, first: Pointer, at: Pos2) {
        self.input.pan = Some((first, at));
        self.input.finger_moved = false;
    }

    pub(super) fn navigation_pointer(&mut self, p: Pointer, pos: Pos2) -> bool {
        let owner = self.input.pan.map(|(first, _)| (first.source, first.id))
            .or_else(|| self.input.resize.as_ref().map(|d| d.owner))
            .or_else(|| self.input.turn.map(|d| d.0));
        if owner != Some((p.source, p.id)) {
            if let Some((first, at)) = self.input.pan
                && first.source == Source::Finger && p.phase == Phase::Down && pos.is_finite()
            {
                match p.source {
                    Source::Finger if self.in_canvas(pos) => {
                        self.input.pan = None;
                        self.join_pinch(first, at, self.input.finger_moved);
                        self.gesture(p, pos);
                    }
                    // A genuine pen contact takes priority over a resting hand.
                    Source::Pen | Source::Eraser => {
                        self.input.pan = None;
                        return false;
                    }
                    _ => {}
                }
            }
            return true;
        }
        if p.phase == Phase::Cancel || p.phase == Phase::Up && !pos.is_finite() {
            return self.cancel_navigation();
        }
        if !matches!(p.phase, Phase::Move | Phase::Up) || !pos.is_finite() {
            return true;
        }
        if let Some((first, prev)) = self.input.pan {
            self.timing.transform();
            if p.phase == Phase::Move && prev != pos {
                self.view.gesture(prev, pos, 1., 0.);
                self.input.pan = Some((first, pos));
                if first.source == Source::Finger {
                    self.input.finger_moved = true;
                    self.view.constrain_touch();
                }
            }
        } else if let Some(mut drag) = self.input.resize.take() {
            self.timing.control();
            // Fast drags can arrive as a down/up pair with no intermediate
            // motion. Trust a release-only displacement inside the viewport.
            // Never replace an actual preview with a late release position.
            if p.phase == Phase::Move || (!drag.moved && self.view.rect.contains(pos)) {
                let adjust = pos - drag.at;
                drag.moved |= pos != drag.at;
                drag.size = if adjust.x == 0. {
                    drag.initial.0
                } else {
                    (drag.initial.0 + adjust.x * 2. / self.view.zoom).round().clamp(1., 1200.)
                };
                drag.hardness = (drag.initial.1 + adjust.y / 150.).clamp(0., 1.);
            }
            if p.phase == Phase::Move {
                self.input.resize = Some(drag);
            } else if drag.valid_for(self) {
                // Commit exactly the preview. Some devices release with a
                // different position after the cursor leaves the window.
                let brush = self.brush_mut();
                brush.size = drag.size;
                brush.hardness = drag.hardness;
            }
        } else if let Some((_, centre, start, base)) = self.input.turn {
            self.timing.transform();
            let mut target = base + (pos - centre).angle() - start;
            if self.raw.modifiers.shift {
                target = ((target.to_degrees() / 15.).round() * 15.).to_radians();
            }
            self.view.gesture(centre, centre, 1., target - self.view.radians);
        }
        if p.phase == Phase::Up {
            self.release_navigation();
        }
        true
    }

    fn release_navigation(&mut self) {
        self.input.pan = None;
        self.input.turn = None;
        self.input.resize = None;
        self.input.hover = None;
        self.input.hovering_pen = false;
        self.input.nib = None;
        self.context.request_repaint();
    }

    /// Back/Escape releases the live gesture before dismissing a panel or
    /// leaving the project. Keep the last pan/zoom. A cancelled adjustment
    /// restores the same values that a platform pointer cancellation would.
    pub(crate) fn cancel_navigation(&mut self) -> bool {
        if let Some((_, centre, _, base)) = self.input.turn {
            self.view.gesture(centre, centre, 1., base - self.view.radians);
        } else if self.input.pan.is_none() && self.input.resize.is_none()
            && !self.input.gesture.active()
        {
            return false;
        }
        self.input.gesture = Gesture::default();
        self.release_navigation();
        true
    }
}
