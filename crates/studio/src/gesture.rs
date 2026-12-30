//! Reproduce the workbench's gesture thresholds in logical (DPI independent) points.
use crate::{Phase, Pointer, View};
use egui::{Pos2, Vec2};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};
const TAP: f32 = 5.;
const MIN_SPAN: f32 = 10.;

/// Optional historical behavior, independent of the selected UI layout.
/// Existing settings with no profile retain the current gesture rules.
#[derive(Clone, Copy, Default, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Profile {
    #[default]
    Auto,
    Workbench,
    Studio,
}

impl Profile {
    pub(crate) fn title(self) -> &'static str {
        match self {
            Self::Auto => "自动",
            Self::Workbench => "完整工作台",
            Self::Studio => "独立画室",
        }
    }
    pub(crate) fn platform_code(self) -> u8 {
        match self {
            Self::Auto => 0,
            Self::Workbench => 1,
            Self::Studio => 2,
        }
    }
    pub(crate) fn pick_delay(self) -> Duration {
        Duration::from_millis(if self == Self::Studio { 425 } else { 420 })
    }
    fn tap_us(self) -> u64 {
        if self == Self::Studio { 300_000 } else { 360_000 }
    }
}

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
    pub profile: Profile,
    pub palm_guard: bool,
    pub auto_pan: bool,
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
            profile: Profile::Auto,
            palm_guard: true,
            auto_pan: false,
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
    pub(crate) fn apply_profile(&mut self, profile: Profile) {
        self.profile = profile;
        if profile == Profile::Auto {
            return;
        }
        self.palm_guard = true;
        self.hold_pick = true;
        self.tap_undo = true;
        self.tap_redo = true;
        self.tap_focus = false;
        self.hover = profile == Profile::Workbench;
        self.barrel = if profile == Profile::Studio {
            Barrel::Erase
        } else {
            Barrel::Pick
        };
    }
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
    id:u64,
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
    profile: Profile,
    locked:bool,
    // The first two contacts own the pinch. Android and Windows can
    // recycle a smaller pointer ID before the previous gesture ends.
    touches: Vec<Touch>,
    pair: Option<Pair>,
    started: u64,
    hold: Option<Instant>,
    count: usize,
    tap_blocked: bool,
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
fn between(touches: &[Touch]) -> Option<(Pos2, Vec2)> {
    let [one,two,..]=touches else{return None;};
    let (a,b)=(one.current,two.current);
    Some((a + (b - a) * 0.5, b - a))
}
impl Gesture {
    pub(crate) fn prepare(&mut self, profile: Profile) {
        if !self.active() {
            self.profile = profile;
        }
    }
    pub fn sampling(&self) -> bool {
        self.sampling
    }
    pub(crate) fn pending_pick(&self) -> Option<Pos2> {
        if self.profile == Profile::Auto || self.hold.is_none() && !self.sampling {
            return None;
        }
        self.touches.first().map(|t| t.start)
    }
    pub fn active(&self) -> bool {
        !self.touches.is_empty()
    }
    pub(crate) fn navigating(&self) -> bool {
        !self.locked&&(self.dragging || (self.moved && self.pair.is_some()))
    }
    pub fn contains(&self, id: u64) -> bool {
        self.touches.iter().any(|t| t.id==id)
    }
    /// A previous finger already drew or sampled. Its movement belongs
    /// to that operation, not to the pinch starting at the current pose.
    pub(crate) fn disallow_tap(&mut self) {
        self.tap_blocked = true;
        self.hold = None;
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
        self.touches.first().map(|t| t.current)
    }
    pub fn process(&mut self, p: Pointer, pos: Pos2, view: &mut View, pick: bool) -> Action {
        match p.phase {
            Phase::Down => {
                if self.touches.is_empty() {
                    let touches=std::mem::take(&mut self.touches);
                    *self = Self { profile: self.profile, started: p.time_us, touches, ..Self::default() };
                }
                self.locked|=view.locked;
                let new=Touch{id:p.id,start:pos,current:pos};
                if let Some(t)=self.touches.iter_mut().find(|t|t.id==p.id){*t=new;}
                else{self.touches.push(new);}
                self.count = self.count.max(self.touches.len());
                self.hold = (pick && self.count == 1).then(|| Instant::now() + self.profile.pick_delay());
                self.sampling = false;
                self.rebase(*view);
            }
            Phase::Move | Phase::Up => {
                self.locked|=view.locked;
                let n = self.touches.len();
                let Some(index) = self.touches.iter().position(|t|t.id==p.id) else {
                    return Action::None;
                };
                let t=&mut self.touches[index];
                let old = t.current;
                t.current = pos;
                let distance = t.start.distance(pos);
                let slop = if self.profile == Profile::Studio && self.count == 1 { 7. } else { TAP };
                if distance > slop {
                    // An extra finger can invalidate a tap without turning
                    // a stationary pair into a navigation gesture.
                    if index<2{self.moved=true;}else{self.tap_blocked=true;}
                    self.hold = None;
                }
                // UI batches can contain a complete hold before a frame
                // gets to run the stationary timer. Use the event clock for
                // that interval, never subtract it from a host Instant.
                if self.profile != Profile::Auto && self.hold.is_some() && n == 1
                    && Duration::from_micros(p.time_us.saturating_sub(self.started))
                        >= self.profile.pick_delay()
                {
                    self.hold = None;
                    self.sampling = true;
                }
                let pick = self.sampling && n == 1;
                // The full workbench can continue a pinch as a one-finger
                // pan. Never start that pan from an UP packet on its own.
                let slide = self.count == 1 || (self.profile == Profile::Workbench
                    && (p.phase == Phase::Move || self.dragging));
                if !self.locked && n == 1 && slide && !pick && (self.dragging || distance > slop) {
                    // Direct translation avoids two inverse transforms (and
                    // their accumulated roundoff) on every historical point.
                    view.fitted = false;
                    view.pan += pos - if self.dragging { old } else { t.start };
                    view.constrain_touch();
                    self.dragging = true;
                } else if index<2 && let Some(pair) = &mut self.pair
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
                    self.touches.remove(index);
                    self.hold = None;
                    self.sampling = false;
                    self.rebase(*view);
                    if self.touches.len() == 1
                        && let Some(last) = self.touches.first_mut()
                    {
                        last.start = last.current;
                    }
                    if self.touches.is_empty()
                        && !self.moved
                        && !self.tap_blocked
                        && self.count > 1
                        && p.time_us.saturating_sub(self.started) < self.profile.tap_us()
                    {
                        return Action::Tap(self.count);
                    }
                }
                if pick {
                    return Action::Pick(pos);
                }
            }
            Phase::Cancel => {
                let Some(index)=self.touches.iter().position(|t|t.id==p.id)else{return Action::None;};
                if self.touches.len()>=3 {
                    // A rejected palm cancels only that contact. Family-wide
                    // cancellations still deliver a terminal for each owner.
                    self.touches.remove(index);
                    self.disallow_tap();
                    self.sampling=false;
                    self.rebase(*view);
                }else{
                    *self=Self::default();
                }
            }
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
    fn profiles_preserve_individual_calibration_and_auto_keeps_manual_toggles() {
        let mut c: Controls = serde_json::from_str(
            r#"{"floor":0.15,"peak":0.8,"exponent":1.65,"left_handed":true,"pressure_enabled":false}"#
        ).unwrap();
        assert_eq!(c.profile, Profile::Auto);
        assert!(c.palm_guard);
        assert!(!c.auto_pan);
        c.auto_pan=true;
        c.apply_profile(Profile::Studio);
        assert_eq!(c.barrel, Barrel::Erase);
        assert!(!c.hover && !c.tap_focus);
        c.apply_profile(Profile::Workbench);
        assert_eq!(c.barrel, Barrel::Pick);
        assert!(c.hover && !c.tap_focus && c.tap_undo && c.tap_redo && c.hold_pick);
        c.barrel = Barrel::Smudge;
        c.palm_guard = false;
        c.apply_profile(Profile::Auto);
        assert_eq!(c.barrel, Barrel::Smudge);
        assert!(!c.palm_guard && c.auto_pan && c.left_handed && !c.pressure_enabled);
        assert_eq!((c.floor,c.peak,c.exponent),(0.15,0.8,1.65));
        let saved: Controls = serde_json::from_slice(&serde_json::to_vec(&c).unwrap()).unwrap();
        assert!(saved == c);
    }
    #[test]
    fn timing_is_pinned_until_the_last_finger_lifts() {
        for (profile, cutoff) in [(Profile::Studio, 300_000), (Profile::Workbench, 360_000)] {
            let mut view = View::new([800,600]);
            view.layout(Rect::from_min_size(Pos2::ZERO,vec2(800.,600.)));
            for count in [2,3] {
                for end in [cutoff-1,cutoff] {
                    let mut g = Gesture::default();
                    g.prepare(profile);
                    for id in 1..=count {
                        g.process(event(id,Phase::Down,id-1),pos2(id as f32*70.,120.),&mut view,true);
                        g.prepare(if profile == Profile::Studio { Profile::Workbench } else { Profile::Studio });
                    }
                    assert!(g.hold.is_none());
                    for id in (2..=count).rev() {
                        g.process(event(id,Phase::Up,end-1),pos2(id as f32*70.,120.),&mut view,true);
                    }
                    let result=g.process(event(1,Phase::Up,end),pos2(70.,120.),&mut view,true);
                    assert_eq!(matches!(result, Action::Tap(n) if n == count as usize),end<cutoff);
                }
            }
        }
    }
    #[test]
    fn navigation_pick_can_finish_within_a_single_native_packet() {
        let mut v=View::new([640,480]);
        v.layout(Rect::from_min_size(Pos2::ZERO,vec2(640.,480.)));
        let start=pos2(280.,210.);
        for (profile,micros) in [(Profile::Workbench,420_000),(Profile::Studio,425_000)] {
            for end in [micros-1,micros] {
                let mut g=Gesture::default();
                g.prepare(profile);
                g.process(event(1,Phase::Down,0),start,&mut v,true);
                assert_eq!(g.pending_pick(),Some(start));
                let result=g.process(event(1,Phase::Up,end),start,&mut v,false);
                assert_eq!(matches!(result,Action::Pick(at) if at==start),end==micros);
                assert!(g.pending_pick().is_none() && !g.sampling() && !g.active());
            }
            let mut g=Gesture::default();
            g.prepare(profile);
            g.process(event(1,Phase::Down,0),start,&mut v,true);
            g.process(event(1,Phase::Move,1000),start+vec2(30.,0.),&mut v,false);
            assert!(matches!(g.process(event(1,Phase::Up,micros+100),start,&mut v,false),Action::None));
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
    fn a_recycled_lower_id_cannot_steal_the_pinch_when_a_third_contact_slides_or_is_rejected(){
        for profile in [Profile::Auto,Profile::Workbench,Profile::Studio]{
            let mut view=View::new([800,600]);
            view.layout(Rect::from_min_size(Pos2::ZERO,vec2(800.,600.)));
            let original=(view.pan,view.zoom,view.radians,view.fitted);
            let mut g=Gesture::default();
            g.prepare(profile);
            let a=pos2(140.,250.);
            let b=pos2(460.,250.);
            let anchor=view.document(a+(b-a)*0.5);
            for (id,at) in [(8,a),(12,b),(2,pos2(685.,420.))]{
                g.process(event(id,Phase::Down,1),at,&mut view,true);
            }
            g.process(event(2,Phase::Move,2),pos2(780.,530.),&mut view,true);
            assert_eq!(original,(view.pan,view.zoom,view.radians,view.fitted));
            assert!(!g.navigating());
            g.process(event(12,Phase::Move,3),pos2(540.,250.),&mut view,true);
            assert!((view.zoom-original.1*1.25).abs()<0.0001);
            assert!(view.screen(anchor).distance(pos2(340.,250.))<0.001);
            let stable=(view.pan,view.zoom,view.radians);
            for clock in [4,5]{
                g.process(event(2,Phase::Cancel,clock),pos2(2.,2.),&mut view,true);
                assert!(g.contains(8) && g.contains(12) && !g.contains(2));
                assert_eq!(stable,(view.pan,view.zoom,view.radians));
            }
            g.process(event(12,Phase::Move,6),pos2(620.,250.),&mut view,true);
            assert!((view.zoom-original.1*1.5).abs()<0.0001);
            assert!(view.screen(anchor).distance(pos2(380.,250.))<0.001);
            for id in [8,12]{
                g.process(event(id,Phase::Cancel,7),pos2(0.,0.),&mut view,true);
            }
            assert!(!g.active() && !g.sampling());
        }
    }
    #[test]
    fn removing_an_owner_rebases_on_the_remaining_pair_and_disarms_the_three_finger_tap(){
        for move_after in [true,false]{
            let mut view=View::new([800,600]);
            view.layout(Rect::from_min_size(Pos2::ZERO,vec2(800.,600.)));
            let mut g=Gesture::default();
            let before=(view.pan,view.zoom,view.radians);
            for (id,x) in [(8,100.),(12,320.),(2,480.)]{
                g.process(event(id,Phase::Down,100),pos2(x,250.),&mut view,true);
            }
            g.process(event(8,Phase::Cancel,110),pos2(0.,0.),&mut view,true);
            assert_eq!(before,(view.pan,view.zoom,view.radians));
            let x=if move_after{560.}else{480.};
            g.process(event(2,Phase::Move,120),pos2(x,250.),&mut view,true);
            assert!((view.zoom-before.1*(x-320.)/160.).abs()<0.0001);
            for (id,x) in [(12,320.),(2,x)]{
                let action=g.process(event(id,Phase::Up,140),pos2(x,250.),&mut view,true);
                assert!(matches!(action,Action::None));
            }
            assert!(!g.active());
        }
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
