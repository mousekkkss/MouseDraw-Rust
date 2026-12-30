//! Eyedropper and finger-hold colour are live previews until the real lift.
//! A rejected contact must restore the previous swatch, including transparent ink.
use super::{Desk, Phase, Pointer, Pos2, Source};
use crate::View;

/// Temporary palette action, independent of both the permanent eyedropper
/// and dragging a colour disc off a toolbar.
#[derive(Clone, Copy)]
pub(crate) struct PalettePick {
    project: u64,
    layer: u64,
    tool: u16,
    background: bool,
    first: Option<(Pointer, Pos2)>,
}

impl PalettePick {
    fn current(&self, d: &Desk) -> bool {
        d.projects.current.key == self.project && d.editor.doc().active == self.layer
            && d.tool_id() == self.tool && !d.gallery.open && !d.close
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Preview {
    project: u64,
    layer: u64,
    view: View,
    scale: f32,
    background: bool,
    transparent: bool,
    original: [u8; 3],
    applied: Option<[u8; 3]>,
    pending: Option<Pos2>,
    hide: bool,
    pub(super) invalid: bool,
}

impl Preview {
    fn new(d: &Desk) -> Self {
        let background = d.input.palette_pick
            .map_or(d.input.picker && d.input.pick_background, |t| t.background);
        Self {
            project: d.projects.current.key,
            layer: d.editor.doc().active,
            view: d.view,
            scale: d.ppp,
            background,
            transparent: d.shell.transparent,
            original: if background { d.background } else { d.color },
            applied: None,
            pending: None,
            hide: false,
            invalid: false,
        }
    }
    fn current(&self, d: &Desk) -> bool {
        !self.invalid && d.projects.current.key == self.project
            && d.editor.doc().active == self.layer && d.ppp == self.scale
            && self.view.rect == d.view.rect && self.view.pan == d.view.pan
            && self.view.zoom == d.view.zoom && self.view.radians == d.view.radians
            && self.view.size == d.view.size && self.view.mirror == d.view.mirror
            && (d.input.sampling.is_some() || d.input.gesture.sampling())
    }
}

impl Desk {
    pub(crate) fn arm_palette_pick(&mut self, background: bool) {
        self.cancel_pick();
        self.input.palette_pick = Some(PalettePick {
            project: self.projects.current.key,
            layer: self.editor.doc().active,
            tool: self.tool_id(),
            background,
            first: None,
        });
        self.context.request_repaint();
    }

    pub(super) fn begin_palette_pick(&mut self, p: Pointer, pos: Pos2) -> bool {
        let Some(request) = self.input.palette_pick else { return false; };
        if !request.current(self) {
            self.cancel_pick();
            return false;
        }
        if self.input.ui.is_some() || self.input.gesture.active() || self.input.space
            || p.buttons & 4 != 0 || !self.in_canvas(pos)
        {
            return false;
        }
        if let Some(request) = &mut self.input.palette_pick {
            request.first = Some((p, pos));
        }
        self.input.sampling = Some((p.source, p.id));
        self.pick(pos);
        true
    }

    /// Palette history and preference saves can run before a native lift.
    /// A preview may be visible for many frames without becoming a choice.
    pub(crate) fn committed_ink(&self) -> (mousedraw_canvas::Tool, [u8; 3], [u8; 3]) {
        if let Some(original) = self.selections.underlying_tool() { return original; }
        let mut colors = [self.color, self.background];
        if let Some(t) = self.input.pick {
            let slot = usize::from(t.background);
            if t.applied == Some(colors[slot]) { colors[slot] = t.original; }
        }
        (self.tool, colors[0], colors[1])
    }

    /// Direct picks keep ownership even when a floating toolbar is crossed.
    /// A held finger uses its own handoff logic for a second finger or pen.
    pub(super) fn pick_pointer(&mut self, p: Pointer, pos: Pos2) -> bool {
        let id = (p.source, p.id);
        if self.input.pick.is_some_and(|v| !v.current(self))
            || self.input.palette_pick.is_some_and(|v| !v.current(self))
        {
            self.cancel_pick();
            return p.phase != Phase::Down;
        }
        if self.input.finger_hold.is_some() { return false; }
        if self.input.gesture.sampling() {
            if p.source != Source::Finger {
                if p.phase != Phase::Down { return true; }
                self.cancel_pick();
            } else if self.input.gesture.contains(p.id) {
                if p.phase == Phase::Leave {
                    self.cancel_pick();
                } else {
                    self.gesture(p, pos);
                }
                return true;
            }
            return false;
        }
        let Some(owner) = self.input.sampling else { return false; };
        if id != owner {
            if owner.0 == Source::Finger && p.source == Source::Finger && p.phase == Phase::Down
                && let Some((first, current)) = self.input.palette_pick.and_then(|t| t.first)
                && self.in_canvas(pos)
            {
                self.cancel_pick();
                self.join_pinch(first, current, true);
                self.gesture(p, pos);
                return true;
            }
            if p.phase == Phase::Down && owner.0 == Source::Finger
                && matches!(p.source, Source::Pen | Source::Eraser)
            {
                let once = self.input.palette_pick;
                self.cancel_pick();
                // A rejected finger must not turn the intended pen pick
                // into a stroke, even if the pen arrived in the same batch.
                self.input.palette_pick = once;
                return false;
            }
            return true;
        }
        match p.phase {
            Phase::Move => {
                if let Some((_, current)) = self.input.palette_pick.as_mut().and_then(|t| t.first.as_mut()) {
                    *current = pos;
                }
                self.move_pick(pos);
            }
            Phase::Up => self.accept_pick(pos),
            Phase::Down | Phase::Cancel | Phase::Leave | Phase::Hover => {
                let once = self.input.palette_pick;
                self.cancel_pick();
                if p.phase == Phase::Down { self.input.palette_pick = once; }
                return p.phase != Phase::Down;
            }
        }
        true
    }

    fn apply_pick(&mut self, pos: Pos2) -> bool {
        if !self.in_canvas(pos) { return false; }
        let Some(rgb) = self.sample_color(pos) else { return false; };
        let Some(t) = &mut self.input.pick else { return false; };
        t.applied = Some(rgb);
        self.input.pick_feedback = Some((pos, t.original, rgb));
        self.input.hover = None;
        if t.background {
            self.background = rgb;
        } else {
            self.color = rgb;
            self.shell.transparent = false;
        }
        true
    }

    pub(crate) fn pick(&mut self, pos: Pos2) {
        self.input.pick = Some(Preview::new(self));
        self.input.pick_feedback = None;
        self.apply_pick(pos);
    }

    /// A 101×101 all-layer sample per coalesced pointer would make a
    /// slow display fall further behind. Only defer moves, never the lift.
    pub(super) fn move_pick(&mut self, pos: Pos2) {
        if self.input.pick.is_none() {
            self.pick(pos);
            return;
        }
        let visible = self.view.hit(pos) && self.in_canvas(pos);
        if let Some(t) = &mut self.input.pick {
            t.hide = !visible;
            if visible { t.pending = Some(pos); }
            else { self.input.pick_feedback = None; }
        }
    }

    pub(crate) fn flush_pick(&mut self) {
        if self.input.palette_pick.is_some_and(|t| !t.current(self)) {
            self.cancel_pick();
            return;
        }
        let Some(t) = self.input.pick else { return; };
        if !t.current(self) {
            self.cancel_pick();
        } else if let Some(pos) = t.pending {
            if let Some(preview) = &mut self.input.pick { preview.pending = None; }
            if !self.apply_pick(pos) || t.hide {
                self.input.pick_feedback = None;
            }
        }
    }

    pub(super) fn accept_pick(&mut self, pos: Pos2) {
        if self.input.pick.is_none() {
            // A complete long hold may arrive between two display frames.
            self.pick(pos);
        } else if !self.apply_pick(pos)
            && let Some(previous) = self.input.pick.and_then(|t| t.pending)
            && previous != pos
        {
            self.apply_pick(previous);
        }
        self.input.pick = None;
        self.input.palette_pick = None;
        self.input.sampling = None;
        self.input.pick_feedback = None;
    }

    pub(crate) fn cancel_pick(&mut self) -> bool {
        let once = self.input.palette_pick.take().is_some();
        let Some(t) = self.input.pick.take() else { return once; };
        // A separate command or document switch may already have supplied
        // a new colour. Never overwrite that change with stale UI state.
        if let Some(rgb) = t.applied {
            if t.background {
                if self.background == rgb { self.background = t.original; }
            } else if self.color == rgb {
                self.color = t.original;
                self.shell.transparent = t.transparent;
            }
        }
        self.input.cancel_finger_hold();
        if self.input.gesture.sampling() { self.input.gesture = Default::default(); }
        self.input.sampling = None;
        self.input.pick_feedback = None;
        self.input.hover = None;
        true
    }
}

#[cfg(test)]
mod tests;
