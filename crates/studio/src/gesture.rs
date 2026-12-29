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
    view: View,
    origin: Pos2,
    distance: f32,
    angle: f32,
    crossing: bool,
}
#[derive(Default)]
pub struct Gesture {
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
    pub fn contains(&self, id: u64) -> bool {
        self.touches.contains_key(&id)
    }
    fn rebase(&mut self, view: View) {
        self.pair = between(&self.touches).map(|(origin, v)| Pair {
            view,
            origin,
            distance: v.length().max(MIN_SPAN),
            angle: v.angle(),
            crossing: v.length() < MIN_SPAN,
        });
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
                if n == 1 && !pick && (self.dragging || distance > TAP) {
                    view.gesture(if self.dragging { old } else { t.start }, pos, 1., 0.);
                    self.dragging = true;
                } else if let Some(pair) = &mut self.pair
                    && let Some((mid, v)) = between(&self.touches)
                {
                    let span = v.length();
                    if span < MIN_SPAN {
                        pair.crossing = true;
                    }
                    if pair.crossing && span >= MIN_SPAN + 4. {
                        pair.view.radians = view.radians;
                        pair.angle = v.angle();
                        pair.crossing = false;
                    }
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
                    if self.moved {
                        let base = pair.view.radians.to_degrees();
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
                        let anchor = pair.view.document(pair.origin);
                        view.fitted = false;
                        view.zoom =
                            (pair.view.zoom * span.max(MIN_SPAN) / pair.distance).clamp(0.005, 64.);
                        view.radians = angle.to_radians();
                        view.pan += mid - view.screen(anchor);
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
