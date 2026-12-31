use super::*;
use egui::{Rect, pos2, vec2};

fn paired(n: usize) -> Vec<Desk> {
    let mut editor = Editor::new(Document::new(96, 72, Depth::Sixteen).unwrap());
    editor.add_layer().unwrap();
    editor.add_mask(true).unwrap();
    editor.activate(1);
    let mut desks = connected_with(n, Policy::default(), None, Some(editor.doc().clone()));
    poll(&mut desks, |ds| {
        ds.iter().all(|d| {
            let s = state(d);
            s.handoff.eligible.len() == s.connected && s.connected > 0 && s.stats.pending == 0
        })
    });
    for (i, d) in desks.iter_mut().enumerate() {
        d.view = crate::View::new(d.editor.doc().dimensions());
        d.view.layout(Rect::from_min_size(
            pos2(17., 25.),
            if i == 0 {
                vec2(970., 680.)
            } else {
                vec2(340., 710.)
            },
        ));
    }
    desks
}

#[test]
fn desktop_and_tablet_can_handoff_through_their_actual_sync_panels() {
    use crate::{Event, Phase, Pointer, Source};

    fn frame(d: &mut Desk) -> egui::FullOutput {
        d.run(Duration::from_secs_f64(d.now + 0.016)).0
    }

    fn label(shape: &egui::Shape, text: &str) -> Option<egui::Pos2> {
        match shape {
            egui::Shape::Vec(children) => children.iter().find_map(|s| label(s, text)),
            egui::Shape::Text(t) if t.galley.text() == text => Some(t.pos + t.galley.size() * 0.5),
            _ => None,
        }
    }

    fn tap(d: &mut Desk, text: &str) {
        for _ in 0..3 {
            frame(d);
        }
        let p = frame(d)
            .shapes
            .iter()
            .find_map(|s| label(&s.shape, text).filter(|p| s.clip_rect.contains(*p)))
            .unwrap_or_else(|| panic!("missing visible button {text}"));
        for phase in [Phase::Down, Phase::Up] {
            d.event(Event::Pointer(Pointer {
                phase,
                source: if d.android {
                    Source::Finger
                } else {
                    Source::Mouse
                },
                id: 33,
                pressure: 1.,
                x: p.x * d.ppp,
                y: p.y * d.ppp,
                tilt_x: 0.,
                tilt_y: 0.,
                azimuth: 0.,
                buttons: u32::from(phase == Phase::Down),
                time_us: (d.now * 1e6) as u64 + 500,
            }));
            frame(d);
        }
    }

    for tablet in [[768, 1440], [1504, 2048]] {
        let mut ds = paired(1);
        for d in &mut ds {
            d.size = if d.android { tablet } else { [1366, 900] };
            d.ppp = if d.android { 2. } else { 1. };
            d.gallery.open = false;
            d.lan.open = true;
        }
        assert!(ds[0].editor.activate(2) && ds[0].editor.edit_mask(true));
        ds[0].view.mirror = true;
        tap(&mut ds[0], "发送接画位置");
        poll(&mut ds, |ds| !state(&ds[1]).handoff.offers.is_empty());
        tap(&mut ds[1], "忽略");
        poll(&mut ds, |ds| state(&ds[1]).handoff.offers.is_empty());
        assert!(ds[1].lan.open && !ds[1].view.mirror);
        assert_eq!(ds[1].editor.doc().active, 1);
        tap(&mut ds[0], "发送接画位置");
        poll(&mut ds, |ds| !state(&ds[1]).handoff.offers.is_empty());
        let before = ds[1].editor.revision();
        // The tablet overlay refreshes view.locked from the workspace each frame.
        ds[1].creative_example(0);
        ds[1].test_camera_lock(true);
        tap(&mut ds[1], "接着画");
        assert!(ds[1].view.locked && ds[1].lan.open && !ds[1].view.mirror);
        assert_eq!(state(&ds[1]).handoff.offers.len(), 1);
        ds[1].test_camera_lock(false);
        ds[1].color = [43, 76, 158];
        let local_size = ds[1].brush().size;
        tap(&mut ds[1], "接着画");
        frame(&mut ds[1]);
        assert!(!ds[1].lan.open && ds[1].view.mirror);
        assert!(ds[1].editor.doc().edit_mask);
        assert_eq!(ds[1].editor.doc().active, 2);
        assert_eq!(ds[1].editor.revision(), before);
        assert_eq!(ds[1].color, [43, 76, 158]);
        assert_eq!(ds[1].brush().size, local_size);
        poll(&mut ds, |ds| state(&ds[1]).handoff.offers.is_empty());
    }
}

#[test]
fn one_peer_can_resume_a_rotated_mask_without_changing_shared_pixels() {
    let mut ds = paired(2);
    let host = &mut ds[0];
    assert!(host.editor.activate(2) && host.editor.edit_mask(true));
    host.view.fitted = false;
    host.view.mirror = true;
    host.view.radians = -0.75;
    host.view.zoom = 15.;
    host.view.pan = vec2(17., -36.);
    let center = host.view.document(host.view.rect.center());
    let target = state(host).handoff.eligible[0];
    host.send_place(target).unwrap();
    poll(&mut ds, |ds| {
        ds[1..].iter().any(|d| !state(d).handoff.offers.is_empty())
    });
    let i = if state(&ds[1]).handoff.offers.is_empty() {
        2
    } else {
        1
    };
    let tablet = &mut ds[i];
    let (to_pc, place) = state(tablet).handoff.offers[0];
    let before = tablet.editor.revision();
    assert!(tablet.view.fitted && !tablet.view.mirror);
    assert_eq!(tablet.editor.doc().active, 1);
    tablet.view.locked = true;
    assert!(tablet.accept_place(to_pc, place).is_err());
    assert_eq!(tablet.editor.doc().active, 1);
    tablet.view.locked = false;
    let spec = StrokeSpec {
        tool: Tool::Brush,
        brush: Brush::default(),
        color: RED,
        seed: 1,
    };
    assert!(
        tablet
            .paint
            .start(&mut tablet.editor, spec, InkPoint::new(20., 20., 1., 0))
    );
    assert!(tablet.accept_place(to_pc, place).is_err());
    tablet.paint.cancel(&mut tablet.editor);
    tablet.accept_place(to_pc, place).unwrap();
    assert_eq!(tablet.editor.revision(), before);
    assert!(tablet.editor.doc().edit_mask);
    assert_eq!(tablet.editor.doc().active, 2);
    assert!(tablet.view.mirror && !tablet.view.fitted);
    assert_eq!(tablet.view.radians, -0.75);
    assert!((tablet.view.zoom - 7.5).abs() < 0.001);
    assert!(
        tablet
            .view
            .document(tablet.view.rect.center())
            .distance(center)
            < 0.001
    );
    // Return the location in the other direction, deliberately fitting
    // the sheet to the desktop instead of copying the tablet's zoom.
    assert!(tablet.editor.activate(1));
    tablet.view.fit();
    tablet.send_place(to_pc).unwrap();
    poll(&mut ds, |ds| !state(&ds[0]).handoff.offers.is_empty());
    assert!(state(&ds[3 - i]).handoff.offers.is_empty());
    let (from, place) = state(&ds[0]).handoff.offers[0];
    assert_eq!(from, target);
    ds[0].accept_place(from, place).unwrap();
    assert!(ds[0].view.fitted && !ds[0].editor.doc().edit_mask);
    assert_eq!(ds[0].editor.doc().active, 1);
    assert!(ds[0].lan.command(Cmd::DismissPlace(from, place)));
    poll(&mut ds, |ds| state(&ds[0]).handoff.offers.is_empty());
    assert!(ds.iter().all(|d| state(d).stats.revision == 0));
}

#[test]
fn resuming_in_both_directions_targets_the_right_plane_and_keeps_each_devices_undo() {
    fn resume(ds: &mut [Desk], from: usize) {
        let to = 1 - from;
        let target = state(&ds[from]).handoff.eligible[0];
        ds[from].send_place(target).unwrap();
        poll(ds, |ds| !state(&ds[to]).handoff.offers.is_empty());
        let (peer, place) = state(&ds[to]).handoff.offers[0];
        ds[to].accept_place(peer, place).unwrap();
        assert!(ds[to].lan.command(Cmd::DismissPlace(peer, place)));
    }

    let mut ds = paired(1);
    assert!(ds[0].editor.activate(2) && ds[0].editor.edit_mask(true));
    resume(&mut ds, 0);
    ink_with_tool(&mut ds[1], Tool::Eraser, 21., RED);
    poll(&mut ds, |ds| converged(ds, 1));
    for d in &ds {
        let layer = d.editor.doc().layer(2).unwrap();
        assert!(layer.pixels.is_empty());
        let mask = layer.mask.as_ref().unwrap();
        assert_eq!(mask.pixel(44, 21)[3], 0);
        assert_eq!(mask.pixel(44, 50)[3], u16::MAX);
    }
    assert!(ds[0].editor.activate(1) && ds[1].editor.edit_mask(false));
    resume(&mut ds, 1);
    assert_eq!(ds[0].editor.doc().active, 2);
    assert!(!ds[0].editor.doc().edit_mask);
    ink(&mut ds[0], 50., GREEN);
    poll(&mut ds, |ds| converged(ds, 2));
    for d in &ds {
        let doc = d.editor.doc();
        assert!(doc.layer(1).unwrap().pixels.is_empty());
        assert_eq!(doc.layer(2).unwrap().pixels.pixel(44, 50), GREEN);
    }
    // Location messages do not add steps to either device's undo history.
    ds[1].undo();
    poll(&mut ds, |ds| converged(ds, 3));
    let layer = ds[0].editor.doc().layer(2).unwrap();
    assert!(layer.mask.as_ref().unwrap().is_empty());
    assert_eq!(layer.pixels.pixel(44, 50), GREEN);
    ds[0].undo();
    poll(&mut ds, |ds| converged(ds, 4));
    assert!(ds[1].editor.doc().layer(2).unwrap().pixels.is_empty());
}

#[test]
fn unsynced_work_invalidates_location_and_reconnect_never_restores_a_stale_offer() {
    let mut ds = paired(1);
    let old_target = state(&ds[0]).handoff.eligible[0];
    ds[0].send_place(old_target).unwrap();
    poll(&mut ds, |ds| !state(&ds[1]).handoff.offers.is_empty());
    let (peer, old) = state(&ds[1]).handoff.offers[0];
    ink(&mut ds[1], 28., RED);
    assert!(ds[1].accept_place(peer, old).is_err());
    assert!(ds[1].send_place(peer).is_err());
    poll(&mut ds, |ds| {
        converged(ds, 1) && state(&ds[1]).handoff.offers.is_empty()
    });
    ds[0].send_place(old_target).unwrap();
    poll(&mut ds, |ds| !state(&ds[1]).handoff.offers.is_empty());
    assert!(ds[1].lan.command(Cmd::Break));
    poll(&mut ds, |ds| {
        state(&ds[1]).connected == 0 && state(&ds[0]).connected == 0
    });
    poll(&mut ds, |ds| {
        converged(ds, 1) && ds.iter().all(|d| state(d).handoff.eligible.len() == 1)
    });
    assert!(state(&ds[1]).handoff.offers.is_empty());
    assert!(ds[0].send_place(old_target).is_err());
}
