//! Scroll under a real, pressed pen. This is a camera operation with a
//! corresponding document-space move, never an OS pointer or a prediction.
use super::{Desk, Phase, Pointer, Pos2, Source};
use crate::View;
use egui::{Rect, Vec2, vec2};
use std::time::{Duration, Instant};

const DWELL: Duration = Duration::from_millis(115);
const MAX_STEP: Duration = Duration::from_millis(28);
const STALE: Duration = Duration::from_millis(2500);
const SPEED: f32 = 440.;

#[derive(Clone, Copy)]
pub(crate) struct Edge {
    owner: (Source,u64),
    project: u64,
    layer: u64,
    pose: View,
    at: Pos2,
    direction: Vec2,
    next: Instant,
    last_motion: Instant,
}

fn edge_vector(rect: Rect, at: Pos2) -> Option<Vec2> {
    if !at.is_finite() || !rect.is_positive() || !rect.contains(at) {
        return None;
    }
    let band = (rect.width().min(rect.height()) * 0.09).min(36.);
    if band < 1. { return None; }
    let axis = |lo:f32,hi:f32| (1. - lo/band).max(0.) - (1. - hi/band).max(0.);
    let a = at-rect.min;
    let b = rect.max-at;
    let v = vec2(axis(a.x,b.x),axis(a.y,b.y));
    (v.length_sq() > 1.0e-8).then_some(v)
}

fn matches_view(a:View,b:View)->bool {
    a.rect==b.rect && a.pan==b.pan && a.zoom==b.zoom && a.radians==b.radians
        && a.mirror==b.mirror && a.size==b.size && !b.locked
}

/// Bound travel along the original document-space ray. Clamping x and y
/// independently would bend the stroke as a rotated sheet reaches a corner.
fn shifted(mut view: View, at: Pos2, delta: Vec2) -> Option<(View,Pos2,bool)> {
    if view.locked || !view.hit(at) || !delta.is_finite() { return None; }
    let origin = view.document(at);
    let shift = view.document(at-delta) - origin;
    let mut t=1_f32;
    for (p,v,limit) in [(origin.x,shift.x,view.size.x),(origin.y,shift.y,view.size.y)] {
        if v > 0. { t=t.min((limit-p)/v); }
        if v < 0. { t=t.min(-p/v); }
    }
    let translation=delta*t;
    if t <= 0. || translation.length_sq() < 1.0e-8 { return None; }
    view.pan += translation;
    view.fitted=false;
    let doc=view.document(at);
    if !doc.is_finite() || doc==origin { return None; }
    let doc=egui::pos2(doc.x.clamp(0.,view.size.x),doc.y.clamp(0.,view.size.y));
    Some((view,doc,t<1.))
}

impl Desk {
    fn edge_allowed(&self, at: Pos2)->bool {
        self.controls.auto_pan && self.raw.focused && !self.view.locked
            && self.input.ink_tool() && self.input.trace.is_none()
            && self.input.spray.is_none() && self.input.ui.is_none()
            && !self.input.gesture.active() && !self.guide_locked()
            && self.touch_can_sample() && self.view.hit(at) && self.in_canvas(at)
    }

    pub(super) fn edge_motion(&mut self,p:Pointer,pos:Pos2,received:Instant) {
        debug_assert_eq!(p.phase,Phase::Move);
        let previous = self.input.edge.take();
        if !matches!(p.source,Source::Pen | Source::Eraser) || p.buttons&1==0
            || !p.pressure.is_finite() || p.pressure<=0. { return; }
        if previous.is_none() && self.input.hover==Some(pos) {return;}
        let Some(direction)=edge_vector(self.view.rect,pos) else {return;};
        if !self.edge_allowed(pos) {return;}
        let owner=(p.source,p.id);
        let project=self.projects.current.key;
        let layer=self.editor.doc().active;
        let next=previous.filter(|old|old.owner==owner && old.project==project && old.layer==layer
            && matches_view(old.pose,self.view) && old.direction.dot(direction)>0.
            && received.saturating_duration_since(old.last_motion)<STALE)
            .map_or(received+DWELL,|old|old.next);
        self.input.edge=Some(Edge{
            owner,project,layer,pose:self.view,at:pos,direction,next,last_motion:received,
        });
    }

    pub(crate) fn advance_edge(&mut self, now:Instant)->Option<Duration> {
        let mut edge=self.input.edge.take()?;
        if self.input.contact!=Some(edge.owner) || self.projects.current.key!=edge.project
            || self.editor.doc().active!=edge.layer || !matches_view(edge.pose,self.view)
            || !self.edge_allowed(edge.at) || now.saturating_duration_since(edge.last_motion)>=STALE
        {return None;}
        if now<=edge.next {
            self.input.edge=Some(edge);
            return Some(edge.next.duration_since(now));
        }
        let elapsed=now.duration_since(edge.next).min(MAX_STEP).as_secs_f32();
        let (view,doc,limit)=shifted(self.view,edge.at,edge.direction*(SPEED*elapsed))?;
        let mut continuation=self.input.last?;
        // In particular do not add frame time to time_us. A delayed driver
        // sample, even one with the same clock tick, is still authoritative.
        continuation.x=doc.x;
        continuation.y=doc.y;
        self.view=view;
        self.paint.constrain_preview();
        self.paint.point(&mut self.editor,continuation);
        self.input.last=Some(continuation);
        if limit {return None;}
        edge.pose=view;
        edge.next=now;
        self.input.edge=Some(edge);
        Some(Duration::ZERO)
    }
}

#[cfg(test)]
mod tests;
