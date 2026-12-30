//! A touch may become a short mark, a hold-to-sample, or one member of a
//! navigation gesture. A pen or mouse never goes through this decision.
use super::{Desk, Input, Phase, Pointer, Pos2, Source, Tool};
use crate::gesture::Profile;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Pending,
    Drawing,
    Sampling,
}

#[derive(Clone, Copy)]
pub(crate) struct Hold {
    first: Pointer,
    start: Pos2,
    current: Pos2,
    born: Instant,
    project: u64,
    layer: u64,
    tool: Tool,
    profile: Profile,
    delay: Option<Duration>,
    stage: Stage,
}

impl Hold {
    fn id(self) -> (Source, u64) {
        (Source::Finger, self.first.id)
    }

    fn slop(self) -> f32 {
        if self.profile == Profile::Studio { 7. } else { 6. }
    }
}

impl Input {
    pub(crate) fn cancel_finger_hold(&mut self) {
        if let Some(h) = self.finger_hold.take()
            && h.stage == Stage::Sampling && self.sampling == Some(h.id())
        {
            self.sampling = None;
            self.pick_feedback = None;
        }
    }

}

impl Desk {
    pub(super) fn note_finger_motion(&mut self, pos:Pos2) {
        let Some((_,start)) = self.input.finger_origin else {return;};
        let sq=(pos-start).length_sq();
        // Once a stroke moved, returning to its start does not turn it
        // back into a tap. A stationary second finger may still undo.
        self.input.finger_moved = match self.controls.profile {
            Profile::Auto => sq>25.,
            Profile::Workbench => sq>=2.5*2.5,
            Profile::Studio => sq>49.,
        };
    }

    pub(super) fn join_pinch(&mut self,first:Pointer,current:Pos2,block_tap:bool) {
        // Preserve the first DOWN clock, but anchor the new gesture at
        // the actual location where the second finger joined it.
        self.gesture(first,current);
        if block_tap {self.input.gesture.disallow_tap();}
        self.input.hover=None;
    }

    pub(super) fn touch_can_sample(&self) -> bool {
        !self.tracing.active()
            && self.drafting.shape().is_none()
            && self.selection_tool_id().is_none()
            && !self.selections.painting()
            && !self.geometry.active()
            && !self.creative_filling()
            && !self.creative_selecting()
            && self.input.extra.is_none()
    }

    fn plain_touch_ink(&self) -> bool {
        self.finger_paint
            && self.input.ink_tool()
            && !self.input.space
            && self.input.ui.is_none()
            && !self.input.gesture.active()
            && self.touch_can_sample()
    }

    pub(super) fn begin_finger_hold(
        &mut self, p: Pointer, pos: Pos2, tool: Tool, received: Instant,
    ) -> bool {
        let profile = self.controls.profile;
        if profile == Profile::Auto || !self.plain_touch_ink()
            || self.input.sampling.is_some() || self.tool != tool
        {
            return false;
        }
        // In the independent studio the provisional mark is visible at
        // once. The full workbench waits for 2.5 logical points or a tap.
        let immediate = profile == Profile::Studio;
        if immediate && !self.controls.hold_pick {
            return false;
        }
        let hold = Hold {
            first: p, start: pos, current:pos, born: received, profile, tool,
            project: self.projects.current.key,
            layer: self.editor.doc().active,
            delay: self.controls.hold_pick.then(|| profile.pick_delay()),
            stage: if immediate { Stage::Drawing } else { Stage::Pending },
        };
        if immediate {
            self.start_canvas_stroke(p, pos, tool, received);
            if self.input.contact != Some(hold.id()) { return true; }
        } else {
            self.raw.events.push(egui::Event::PointerGone);
        }
        self.input.finger_hold = Some(hold);
        self.context.request_repaint();
        true
    }

    fn valid_hold(&self, h: Hold) -> bool {
        self.projects.current.key == h.project && self.editor.doc().active == h.layer
            && self.tool == h.tool && self.controls.profile == h.profile
            && self.plain_touch_ink() && self.in_canvas(h.start)
            && match h.stage {
                Stage::Pending => self.input.contact.is_none() && self.input.sampling.is_none(),
                Stage::Drawing => self.input.contact == Some(h.id()),
                Stage::Sampling => self.input.sampling == Some(h.id()),
            }
    }

    fn rollback_finger(&mut self, h: Hold) {
        if h.stage != Stage::Drawing || self.input.contact != Some(h.id()) { return; }
        self.paint.cancel(&mut self.editor);
        self.timing.cancel();
        if self.guide_locked() { self.guides_interrupt(); }
        self.input.contact = None;
        self.input.spray = None;
        self.input.last = None;
        self.input.trace = None;
        self.input.finger_origin = None;
        self.input.hover = None;
    }

    /// Before UP, a tap still eligible for long-press is provisional. Once
    /// motion disarms it the regular ink transaction owns the real stroke.
    pub(crate) fn abort_finger_hold(&mut self) -> bool {
        let Some(h) = self.input.finger_hold else { return false; };
        if h.stage == Stage::Sampling { self.cancel_pick(); }
        self.rollback_finger(h);
        self.input.cancel_finger_hold();
        true
    }

    pub(super) fn abandon_invalid_finger(&mut self, p: Pointer) {
        if let Some(h) = self.input.finger_hold
            && (p.source, p.id) == h.id()
        {
            self.abort_finger_hold();
        }
    }

    fn pick_from_hold(&mut self, mut h: Hold) {
        self.rollback_finger(h);
        h.stage = Stage::Sampling;
        h.delay = None;
        self.input.finger_hold = Some(h);
        self.input.sampling = Some(h.id());
        self.input.hover = None;
        self.pick(h.start);
        self.context.request_repaint();
    }

    pub(crate) fn tick_finger_hold(&mut self, ctx: &egui::Context) {
        if self.input.gesture.pending_pick().is_some_and(|at|
            !self.controls.hold_pick || !self.touch_can_sample() || !self.in_canvas(at)
        ) {
            self.input.gesture = Default::default();
            self.cancel_pick();
        }
        let Some(h) = self.input.finger_hold else { return; };
        if !self.valid_hold(h) {
            self.abort_finger_hold();
            return;
        }
        let Some(delay) = h.delay else { return; };
        if !self.controls.hold_pick {
            self.input.cancel_finger_hold();
            return;
        }
        let elapsed = h.born.elapsed();
        if elapsed >= delay {
            self.pick_from_hold(h);
        } else {
            ctx.request_repaint_after(delay - elapsed);
        }
    }

    pub(super) fn track_finger(&mut self, p: Pointer, pos: Pos2) -> bool {
        let Some(mut h) = self.input.finger_hold else { return false; };
        if !self.valid_hold(h) {
            self.abort_finger_hold();
            return (p.source, p.id) == h.id() && p.phase != Phase::Down;
        }
        if (p.source, p.id) != h.id() {
            if p.phase != Phase::Down { return h.stage != Stage::Drawing; }
            // A second contact over a toolbar must not turn the first into
            // a brush stroke or feed a stray UP to the toolbar.
            if p.source == Source::Finger && !self.in_canvas(pos) { return true; }
            if h.stage == Stage::Sampling { self.cancel_pick(); }
            self.input.cancel_finger_hold();
            if h.stage == Stage::Drawing {
                // Active-stroke transfer owns rollback and the current
                // location of a finger that has started to paint.
                return false;
            }
            if p.source == Source::Finger {
                self.join_pinch(h.first,h.current,h.stage==Stage::Sampling);
                self.gesture(p, pos);
                return true;
            }
            return false;
        }
        match p.phase {
            Phase::Down | Phase::Cancel => {
                self.abort_finger_hold();
                return p.phase == Phase::Cancel;
            }
            Phase::Hover | Phase::Leave => return true,
            Phase::Move | Phase::Up => {}
        }
        let distance = h.start.distance(pos);
        h.current=pos;
        if distance > h.slop() || !self.controls.hold_pick { h.delay = None; }
        // A whole touch, including its UP, may arrive in a single native
        // batch before the next frame. The sample clock still sees the hold.
        if h.delay.is_some_and(|delay| {
            Duration::from_micros(p.time_us.saturating_sub(h.first.time_us)) >= delay
        }) {
            self.pick_from_hold(h);
            h.stage = Stage::Sampling;
            h.delay = None;
        }
        if h.stage == Stage::Sampling {
            // Keep the last in-canvas sample when a drag ends over a
            // toolbar. Never turn its UP into a toolbar interaction.
            if p.phase == Phase::Up {
                self.accept_pick(pos);
                self.input.cancel_finger_hold();
            } else {
                self.move_pick(pos);
                self.input.finger_hold=Some(h);
            }
            return true;
        }
        if h.stage == Stage::Pending {
            if p.phase == Phase::Move && distance < 2.5 {
                self.input.finger_hold=Some(h);
                return true;
            }
            self.input.finger_hold = None;
            self.start_canvas_stroke(h.first, h.start, h.tool, h.born);
            if self.input.contact != Some(h.id()) { return true; }
            h.stage = Stage::Drawing;
        }
        self.input.finger_hold = (p.phase == Phase::Move && h.delay.is_some()).then_some(h);
        false
    }
}

#[cfg(test)]
mod tests;
