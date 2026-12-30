//! Reproduce the workbench's gesture thresholds in logical (DPI independent) points.
use crate::{Phase, Pointer, View};
use egui::{Pos2, Vec2};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};
const TAP: f32 = 5.;
const MIN_SPAN: f32 = 10.;
const PICK_DELAY: Duration = Duration::from_millis(420);

/// One primary UI contact. Its ID already includes the platform device bits.
/// The platform sends a constant paint pressure for fingers, not measured force.
pub(crate) fn ui_touch(id: u64, phase: Phase, pos: Pos2) -> Option<egui::Event> {
    use egui::TouchPhase;
    Some(egui::Event::Touch {
        device_id: egui::TouchDeviceId(id >> 32),
        id: egui::TouchId(id),
        phase: match phase {
            Phase::Down => TouchPhase::Start,
            Phase::Move => TouchPhase::Move,
            Phase::Up => TouchPhase::End,
            Phase::Cancel => TouchPhase::Cancel,
            Phase::Leave | Phase::Hover => return None,
        },
        pos,
        force: None,
    })
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Barrel {
    Pick,
    Erase,
    Smudge,
    Undo,
    Recent,
    Ignore,
}
#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Controls {
    pub floor: f32,
    pub peak: f32,
    pub exponent: f32,
    pub barrel: Barrel,
    pub tap_undo: bool,
    pub tap_redo: bool,
    pub tap_focus: bool,
    pub hold_pick: bool,
    pub hover: bool,
    pub pressure_enabled: bool,
    pub left_handed: bool,
}
impl Default for Controls {
    fn default() -> Self {
        Self {
            floor: 0.,
            peak: 1.,
            exponent: 1.,
            barrel: Barrel::Pick,
            tap_undo: true,
            tap_redo: true,
            tap_focus: true,
            hold_pick: true,
            hover: true,
            pressure_enabled: true,
            left_handed: false,
        }
    }
}
impl Controls {
    pub fn pressure(&self, value: f32) -> f32 {
        if !self.pressure_enabled {
            return 1.;
        }
        let floor = self.floor.clamp(0., 0.4);
        let top = self.peak.clamp(floor + 0.1, 1.);
        ((value - floor) / (top - floor))
            .clamp(0., 1.)
            .powf(self.exponent.clamp(0.3, 3.))
            .clamp(0.005, 1.)
    }
}
#[derive(Clone, Copy)]
struct Touch {
    start: Pos2,
    current: Pos2,
}
#[derive(Clone, Copy)]
struct Pair {
    anchor: Pos2,
    zoom: f32,
    rotation: f32,
    origin: Pos2,
    distance: f32,
    angle: f32,
    crossing: bool,
}
impl Pair {
    fn new(view: View, origin: Pos2, delta: Vec2) -> Self {
        let distance = delta.length();
        Self {
            anchor: view.document(origin),
            zoom: view.zoom,
            rotation: view.radians,
            origin,
            distance: distance.max(MIN_SPAN),
            angle: delta.angle(),
            crossing: distance < MIN_SPAN,
        }
    }
}
#[derive(Default)]
pub struct Gesture {
    locked:bool,
    touches: BTreeMap<u64, Touch>,
    pair: Option<Pair>,
    started: u64,
    hold: Option<Instant>,
    count: usize,
    moved: bool,
    dragging: bool,
    sampling: bool,
}
pub enum Action {
    Pick(Pos2),
    Tap(usize),
    None,
}
fn ease(angle: f32, threshold: f32) -> f32 {
    let t = ((angle.abs() / threshold - 1.) * 0.5).clamp(0., 1.);
    angle * t * t * (3. - 2. * t)
}
fn between(touches: &BTreeMap<u64, Touch>) -> Option<(Pos2, Vec2)> {
    let mut it = touches.values();
    let a = it.next()?.current;
    let b = it.next()?.current;
    Some((a + (b - a) * 0.5, b - a))
}
impl Gesture {
    pub fn sampling(&self) -> bool {
        self.sampling
    }
    pub fn active(&self) -> bool {
        !self.touches.is_empty()
    }
    pub(crate) fn navigating(&self) -> bool {
        !self.locked&&(self.dragging || (self.moved && self.pair.is_some()))
    }
    pub fn contains(&self, id: u64) -> bool {
        self.touches.contains_key(&id)
    }
    fn rebase(&mut self, view: View) {
        self.pair = between(&self.touches).map(|(origin, v)| Pair::new(view, origin, v));
        self.dragging = false;
    }
    pub fn timer(&mut self, ctx: &egui::Context) -> Option<Pos2> {
        let deadline = self.hold?;
        if let Some(left) = deadline.checked_duration_since(Instant::now()) {
            ctx.request_repaint_after(left);
            return None;
        }
        self.hold = None;
        self.sampling = true;
        self.touches.values().next().map(|t| t.current)
    }
    pub fn process(&mut self, p: Pointer, pos: Pos2, view: &mut View, pick: bool) -> Action {
        match p.phase {
            Phase::Down => {
                if self.touches.is_empty() {
                    *self = Self::default();
                    self.started = p.time_us;
                }
                self.locked|=view.locked;
                self.touches.insert(
                    p.id,
                    Touch {
                        start: pos,
                        current: pos,
                    },
                );
                self.count = self.count.max(self.touches.len());
                self.hold = (pick && self.count == 1).then(|| Instant::now() + PICK_DELAY);
                self.sampling = false;
                self.rebase(*view);
            }
            Phase::Move | Phase::Up => {
                self.locked|=view.locked;
                let n = self.touches.len();
                let Some(t) = self.touches.get_mut(&p.id) else {
                    return Action::None;
                };
                let old = t.current;
                t.current = pos;
                let distance = t.start.distance(pos);
                if distance > TAP {
                    self.moved = true;
                    self.hold = None;
                }
                let pick = self.sampling && n == 1;
                // The finger left behind by a pinch often slides just before
                // lift. A new down may start a new pair, but the tail alone
                // must never pull the page away from its last pinch anchor.
                if !self.locked&&n == 1 && self.count == 1 && !pick && (self.dragging || distance > TAP) {
                    // Direct translation avoids two inverse transforms (and
                    // their accumulated roundoff) on every historical point.
                    view.fitted = false;
                    view.pan += pos - if self.dragging { old } else { t.start };
                    view.constrain_touch();
                    self.dragging = true;
                } else if let Some(pair) = &mut self.pair
                    && let Some((mid, v)) = between(&self.touches)
                {
                    let span = v.length();
                    if span < MIN_SPAN {
                        pair.crossing = true;
                    }
                    let separated = pair.crossing && span >= MIN_SPAN + 4.;
                    let change = if pair.crossing {
                        0.
                    } else {
                        let deg = (v.angle() - pair.angle).to_degrees();
                        ease((deg + 180.).rem_euclid(360.) - 180., 3.)
                    };
                    if (span - pair.distance).abs() > TAP
                        || mid.distance(pair.origin) > TAP
                        || change.abs() > 0.
                    {
                        self.moved = true;
                    }
                    if self.moved&&!self.locked {
                        let base = pair.rotation.to_degrees();
                        let mut angle = if pair.crossing {
                            view.radians.to_degrees()
                        } else {
                            base + change
                        };
                        let right = (angle / 90.).round() * 90.;
                        if change != 0. && right != base {
                            let offset = angle - right;
                            angle += (ease(offset, 2.07) - offset) * (change.abs() / 6.).min(1.);
                        }
                        view.fitted = false;
                        let zoom = pair.zoom * span.max(MIN_SPAN) / pair.distance;
                        view.zoom = zoom.clamp(0.005, 64.);
                        view.radians = ((angle + 180.).rem_euclid(360.) - 180.).to_radians();
                        view.pan = Vec2::ZERO;
                        view.pan = mid - view.screen(pair.anchor);
                        if view.constrain_touch() {
                            // A reversal should immediately move away from
                            // an edge, without undoing invisible overdrag.
                            pair.anchor = view.document(mid);
                        }
                        if zoom != view.zoom {
                            pair.zoom = view.zoom;
                            pair.distance = span.max(MIN_SPAN);
                        }
                    }
                    if separated {
                        // First apply this midpoint with rotation held. Then
                        // take a consistent origin, zoom, angle and anchor,
                        // as the two fingers may have exchanged sides.
                        *pair = Pair::new(*view, mid, v);
                    }
                }
                if p.phase == Phase::Up {
                    self.touches.remove(&p.id);
                    self.hold = None;
                    self.sampling = false;
                    self.rebase(*view);
                    if self.touches.len() == 1
                        && let Some(last) = self.touches.values_mut().next()
                    {
                        last.start = last.current;
                    }
                    if self.touches.is_empty()
                        && !self.moved
                        && self.count > 1
                        && p.time_us.saturating_sub(self.started) < 360000
                    {
                        return Action::Tap(self.count);
                    }
                }
                if pick {
                    return Action::Pick(pos);
                }
            }
            Phase::Cancel => *self = Self::default(),
            _ => {}
        }
        Action::None
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Rect, pos2, vec2};
    fn event(id: u64, phase: Phase, t: u64) -> Pointer {
        Pointer {
            id,
            source: crate::Source::Finger,
            phase,
            x: 0.,
            y: 0.,
            pressure: 1.,
            tilt_x: 0.,
            tilt_y: 0.,
            azimuth: 0.,
            time_us: t,
            buttons: 0,
        }
    }
    #[test]
    fn a_pinch_tail_does_not_pan_until_a_new_contact_arrives() {
        let mut view = View::new([800, 600]);
        view.layout(Rect::from_min_size(Pos2::ZERO, vec2(800., 600.)));
        let mut g = Gesture::default();
        g.process(event(1, Phase::Down, 1), pos2(160., 180.), &mut view, true);
        g.process(event(2, Phase::Down, 2), pos2(500., 180.), &mut view, true);
        assert!(!g.navigating());
        g.process(event(2, Phase::Move, 3), pos2(650., 190.), &mut view, true);
        assert!(g.navigating());
        g.process(event(2, Phase::Up, 4), pos2(650., 190.), &mut view, true);
        assert!(!g.navigating());
        let after = (view.pan, view.zoom, view.radians);
        g.process(event(1, Phase::Move, 5), pos2(200., 205.), &mut view, true);
        assert_eq!((view.pan, view.zoom, view.radians), after);
        assert!(g.hold.is_none());
        g.process(event(3, Phase::Down, 6), pos2(520., 205.), &mut view, true);
        g.process(event(3, Phase::Move, 7), pos2(610., 205.), &mut view, true);
        assert!(view.zoom > after.1);
        g.process(event(3, Phase::Cancel, 8), pos2(610., 205.), &mut view, true);
        assert!(!g.active());
        let settled = view.pan;
        g.process(event(1, Phase::Down, 9), pos2(130., 120.), &mut view, true);
        g.process(event(1, Phase::Move, 10), pos2(150., 120.), &mut view, true);
        assert_ne!(view.pan, settled);
    }
    #[test]
    fn camera_lock_does_not_convert_pinches_to_taps_or_move_the_camera(){
        let mut v=View::new([1920,1080]);
        v.layout(Rect::from_min_size(Pos2::ZERO,vec2(1000.,700.)));
        let mut g=Gesture::default();
        v.locked=true;
        let old=(v.pan,v.zoom,v.radians,v.fitted);
        let a=pos2(220.,260.);
        let b=pos2(650.,260.);
        let c=pos2(725.,316.);
        for (id,phase,pos) in [(1,Phase::Down,a),(1,Phase::Move,b),(2,Phase::Down,a),(1,Phase::Move,c),(2,Phase::Up,a),(1,Phase::Up,c)]{
            assert!(matches!(g.process(event(id,phase,123),pos,&mut v,false),Action::None));
            assert!(!g.navigating());
        }
        assert_eq!((v.pan,v.zoom,v.radians,v.fitted),old);
        g.process(event(1,Phase::Down,130),a,&mut v,false);
        g.process(event(2,Phase::Down,132),b,&mut v,false);
        g.process(event(1,Phase::Up,135),a,&mut v,false);
        assert!(matches!(g.process(event(2,Phase::Up,143),b,&mut v,false),Action::Tap(2)));
        v.locked=false;
        g.process(event(1,Phase::Down,150),a,&mut v,false);
        g.process(event(1,Phase::Move,170),b,&mut v,false);
        assert_ne!(v.pan,old.0);
    }
    #[test]
    fn ui_reports_touch_phase_and_identity_without_fabricated_pressure() {
        use egui::TouchPhase;
        let key = (31u64 << 32) | 4;
        let point = pos2(3.25, 8.5);
        for (input, expected) in [
            (Phase::Down, TouchPhase::Start),
            (Phase::Move, TouchPhase::Move),
            (Phase::Up, TouchPhase::End),
            (Phase::Cancel, TouchPhase::Cancel),
        ] {
            let Some(egui::Event::Touch {device_id, id, phase, pos, force}) =
                ui_touch(key, input, point)
            else { panic!("missing touch event") };
            assert_eq!(phase, expected);
            assert_eq!((device_id.0, id.0, pos, force), (31, key, point, None));
        }
        assert!(ui_touch(key, Phase::Hover, point).is_none());
        assert!(ui_touch(key, Phase::Leave, point).is_none());
    }
    #[test]
    fn crossed_fingers_preserve_the_off_center_rotated_anchor() {
        for mirror in [false, true] {
            let mut view = View::new([720,480]);
            view.layout(Rect::from_min_size(Pos2::ZERO,vec2(1000.,800.)));
            view.mirror=mirror;
            view.fitted=false;
            view.zoom=1.;
            view.radians=0.31;
            view.pan=vec2(68.,-28.);
            let mut g=Gesture::default();
            let first=pos2(200.,250.);
            let second=pos2(520.,250.);
            let anchor=view.document(first+(second-first)*0.5);
            g.process(event(1,Phase::Down,1),first,&mut view,false);
            g.process(event(2,Phase::Down,2),second,&mut view,false);
            let mut held=0.;
            for (n,p) in [pos2(320.,130.),pos2(515.,247.),pos2(553.,270.),pos2(586.,289.)]
                .into_iter().enumerate(){
                g.process(event(1,Phase::Move,10+n as u64),p,&mut view,false);
                let midpoint=p+(second-p)*0.5;
                assert!(view.screen(anchor).distance(midpoint)<0.003);
                let zoom=p.distance(second).max(MIN_SPAN)/first.distance(second);
                assert!((view.zoom-zoom).abs()<0.0001);
                if n==0{held=view.radians;assert!((held-0.31).abs()>0.1);}
                if n==1||n==2{assert!((view.radians-held).abs()<0.0001);}
            }
        }
    }
    #[test]
    fn reversing_the_finger_at_the_paper_edge_responds_immediately() {
        let mut view = View::new([160,120]);
        view.layout(Rect::from_min_size(Pos2::ZERO,vec2(800.,600.)));
        view.zoom=0.2;
        let mut g=Gesture::default();
        g.process(event(1,Phase::Down,1),pos2(400.,300.),&mut view,true);
        g.process(event(1,Phase::Move,2),pos2(3000.,300.),&mut view,true);
        assert_eq!(view.pan,vec2(376.,0.));
        g.process(event(1,Phase::Move,3),pos2(2990.,300.),&mut view,true);
        assert_eq!(view.pan,vec2(366.,0.));
    }
    #[test]
    fn crossing_contacts_never_flip_the_paper() {
        let mut view = View::new([480, 270]);
        view.layout(Rect::from_min_size(Pos2::ZERO, vec2(1000., 500.)));
        let mut g = Gesture::default();
        g.process(event(1, Phase::Down, 0), pos2(300., 200.), &mut view, false);
        g.process(event(2, Phase::Down, 1), pos2(500., 200.), &mut view, false);
        for x in [450., 490., 499., 501., 512., 520.] {
            g.process(event(1, Phase::Move, 10), pos2(x, 200.), &mut view, false);
            assert!(view.radians.abs() < 0.01);
        }
    }
    #[test]
    fn jitter_must_not_move_paper_and_late_tap_is_ignored() {
        let mut view = View::new([1920, 1080]);
        view.layout(Rect::from_min_size(Pos2::ZERO, vec2(900., 600.)));
        let mut g = Gesture::default();
        for id in 1..=2 {
            g.process(
                event(id, Phase::Down, 1),
                pos2(200. * id as f32, 200.),
                &mut view,
                false,
            );
        }
        for _ in 0..100 {
            for x in [203., 199.] {
                g.process(event(1, Phase::Move, 2), pos2(x, 200.), &mut view, false);
            }
        }
        assert!(view.fitted);
        g.process(
            event(1, Phase::Up, 355000),
            pos2(200., 200.),
            &mut view,
            false,
        );
        assert!(matches!(
            g.process(
                event(2, Phase::Up, 362000),
                pos2(400., 200.),
                &mut view,
                false
            ),
            Action::None
        ));
    }
}
