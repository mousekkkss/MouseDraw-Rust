//! Follow a location over the loopback link and paint through the same physical
//! pen events as the platform adapters. No direct document-space ink injection.
use super::*;
use crate::{Event, Phase, Pointer, Source};
use egui::{Pos2, Vec2, pos2, vec2};
use mousedraw_delta::digest;

const SIZE: [u32; 2] = [640, 512];

#[derive(Clone, Copy)]
struct Pose {
    center: [u32; 2],
    radians: f32,
    span: f32,
    path: [[u32; 2]; 3],
}

const TO_TABLET: Pose = Pose {
    center: [289, 198],
    radians: 0.631,
    span: 240.,
    path: [[237, 222], [246, 196], [255, 208]],
};
const TO_DESKTOP: Pose = Pose {
    center: [346, 303],
    radians: -0.917,
    span: 324.,
    path: [[377, 266], [386, 292], [401, 279]],
};

fn pixel_center([x, y]: [u32; 2]) -> Pos2 {
    pos2(x as f32 + 0.5, y as f32 + 0.5)
}

impl Pose {
    // Compute the expected projection independently of View::screen and
    // View::document. A matching error in those two must not cancel out.
    fn project(self, v: Vec2) -> Vec2 {
        let (s, c) = self.radians.sin_cos();
        vec2(-c * v.x - s * v.y, -s * v.x + c * v.y)
    }

    fn zoom(self, d: &Desk) -> f32 {
        d.view.rect.size().min_elem() / self.span
    }

    fn assert_camera(self, d: &Desk) {
        let v = d.view;
        assert!(v.mirror && !v.fitted);
        assert_eq!(v.radians, self.radians);
        assert!((v.zoom - self.zoom(d)).abs() < 0.001);
        assert!(v.document(v.rect.center()).distance(pixel_center(self.center)) < 0.001);
    }

    fn transfer(self, ds: &mut [Desk], from: usize) {
        let to = 1 - from;
        let sender = &mut ds[from];
        let zoom = self.zoom(sender);
        sender.view.fitted = false;
        sender.view.mirror = true;
        sender.view.radians = self.radians;
        sender.view.zoom = zoom;
        sender.view.pan = self.project((sender.view.size * 0.5).to_pos2() - pixel_center(self.center)) * zoom;
        self.assert_camera(sender);
        let target = state(sender).handoff.eligible[0];
        sender.send_place(target).unwrap();

        let before = ds[to].editor.revision();
        ds[to].view.fit();
        ds[to].view.mirror = false;
        poll(ds, |d| !state(&d[to]).handoff.offers.is_empty());
        assert!(ds[to].view.fitted && !ds[to].view.mirror);
        let (peer, place) = state(&ds[to]).handoff.offers[0];
        ds[to].accept_place(peer, place).unwrap();
        assert!(ds[to].lan.command(Cmd::DismissPlace(peer, place)));
        poll(ds, |d| state(&d[to]).handoff.offers.is_empty());
        assert_eq!(ds[to].editor.revision(), before);
        assert!((zoom - self.zoom(&ds[to])).abs() > 0.01);
        self.assert_camera(&ds[to]);
    }

    fn draw(self, d: &mut Desk) {
        let before = d.editor.revision();
        let events = [(Phase::Down, 0), (Phase::Move, 1), (Phase::Move, 2), (Phase::Up, 2)];
        for (i, (phase, point)) in events.into_iter().enumerate() {
            let v = pixel_center(self.path[point]) - pixel_center(self.center);
            let screen = d.view.rect.center() + self.project(v) * self.zoom(d);
            assert!(d.in_canvas(screen));
            d.event(Event::Pointer(Pointer {
                id: 37,
                source: Source::Pen,
                phase,
                x: screen.x * d.ppp,
                y: screen.y * d.ppp,
                pressure: if phase == Phase::Up { 0. } else { 1. },
                tilt_x: 0.11,
                tilt_y: 0.14,
                azimuth: 0.32,
                buttons: u32::from(phase != Phase::Up),
                time_us: 1_000_000 + i as u64 * 4167,
            }));
            if phase == Phase::Down {
                assert!(d.editor.drawing());
            }
        }
        d.finish_ink();
        assert_ne!(d.editor.revision(), before);
        d.submit_lan();
    }

    fn assert_pixels(self, d: &Desk, color: [u16; 4]) {
        let pixels = d.editor.doc().current_plane();
        for [x, y] in self.path {
            assert_eq!(pixels.pixel(x, y), color, "pen at {x},{y}");
            // Omitting mirror while recentering reflects about the viewport
            // anchor. Ignoring mirror in pen input alone reflects about paper.
            for wrong in [2 * self.center[0] - x, SIZE[0] - x - 1] {
                assert_eq!(pixels.pixel(wrong, y), [0; 4], "unmirrored {wrong},{y}");
            }
        }
    }
}

fn settled(ds: &[Desk], revision: u64) -> bool {
    ds.iter().all(|d| {
        let s = state(d);
        s.connected == 1 && s.handoff.eligible.len() == 1
            && s.conflict.is_none() && !s.local_conflict
    }) && converged(ds, revision)
}

#[test]
fn mirrored_pen_positions_match_both_ways_after_manual_sync_and_reconnect() {
    let doc = Document::new(SIZE[0], SIZE[1], Depth::Sixteen).unwrap();
    let policy = Policy { mode: Mode::Manual, ..Policy::default() };
    let mut ds = connected_with(1, policy, None, Some(doc));
    poll(&mut ds, |d| settled(d, 0));
    for d in &mut ds {
        d.gallery.open = false;
        d.lan.hide();
        d.size = if d.android { [1440, 2304] } else { [1600, 1000] };
        d.ppp = if d.android { 2.5 } else { 1.25 };
        d.view = crate::View::new(SIZE);
        d.event(Event::Focus(true));
        for i in 1..=3 {
            let _ = d.run(Duration::from_millis(16 * i));
        }
        assert!(d.view.rect.is_positive());
        d.select_tool(Tool::Brush);
        *d.brush_mut() = Brush {
            size: 6.,
            hardness: 1.,
            stabilization: 0.,
            adaptive_stabilization: false,
            pressure_size: false,
            ..Brush::default()
        };
        d.color = if d.android { [255, 0, 0] } else { [0, 255, 0] };
    }
    let key = ds[1].projects.current.key;

    TO_TABLET.transfer(&mut ds, 0);
    TO_TABLET.draw(&mut ds[1]);
    poll(&mut ds, |d| state(&d[1]).stats.pending == 1);
    TO_TABLET.assert_pixels(&ds[1], RED);
    assert_eq!(state(&ds[0]).stats.revision, 0);
    assert!(ds[0].editor.doc().current_plane().is_empty());
    let red = digest(ds[1].editor.doc()).unwrap();
    assert!(ds[1].lan.command(Cmd::Sync));
    poll(&mut ds, |d| settled(d, 1));
    assert_eq!(digest(ds[0].editor.doc()).unwrap(), red);
    TO_TABLET.assert_pixels(&ds[0], RED);

    TO_DESKTOP.transfer(&mut ds, 1);
    TO_DESKTOP.draw(&mut ds[0]);
    poll(&mut ds, |d| {
        let stats = &state(&d[0]).stats;
        stats.revision == 2 && stats.pending == 1
    });
    TO_DESKTOP.assert_pixels(&ds[0], GREEN);
    assert_eq!(state(&ds[1]).stats.revision, 1);
    assert_eq!(digest(ds[1].editor.doc()).unwrap(), red);
    let both = digest(ds[0].editor.doc()).unwrap();

    // No explicit second sync. The new connection must reconcile the held
    // desktop edit into the existing tablet copy without replaying its red ink.
    let old = state(&ds[0]).devices[0];
    assert!(ds[1].lan.command(Cmd::Break));
    poll(&mut ds, |d| settled(d, 2) && state(&d[0]).devices[0] != old);
    assert_eq!(ds[1].projects.current.key, key);
    for d in &ds {
        assert_eq!(digest(d.editor.doc()).unwrap(), both);
        TO_DESKTOP.assert_camera(d);
        TO_TABLET.assert_pixels(d, RED);
        TO_DESKTOP.assert_pixels(d, GREEN);
    }
}
