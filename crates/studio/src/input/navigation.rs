//! Manual viewport and brush controls own their pointer through release,
//! even if it crosses a panel. A second touch can join a finger pan.
use super::{Desk, Gesture, Phase, Pointer, Pos2, Source};

impl Desk {
    pub(super) fn begin_pan(&mut self, first: Pointer, at: Pos2) {
        self.input.pan = Some((first, at));
        self.input.finger_moved = false;
    }

    pub(super) fn navigation_pointer(&mut self, p: Pointer, pos: Pos2) -> bool {
        let owner = self.input.pan.map(|(first, _)| (first.source, first.id))
            .or_else(|| self.input.resize.map(|d| d.0))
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
        } else if let Some((_, anchor, initial, hardness)) = self.input.resize {
            self.timing.control();
            let adjust = pos - anchor;
            let diameter = (initial + adjust.x * 2. / self.view.zoom)
                .round().clamp(1., 1200.);
            let b = self.brush_mut();
            b.size = diameter;
            b.hardness = (hardness + adjust.y / 150.).clamp(0., 1.);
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
        if let Some((_, _, size, hardness)) = self.input.resize {
            let brush = self.brush_mut();
            brush.size = size;
            brush.hardness = hardness;
        } else if let Some((_, centre, _, base)) = self.input.turn {
            self.view.gesture(centre, centre, 1., base - self.view.radians);
        } else if self.input.pan.is_none() && !self.input.gesture.active() {
            return false;
        }
        self.input.gesture = Gesture::default();
        self.release_navigation();
        true
    }
}
