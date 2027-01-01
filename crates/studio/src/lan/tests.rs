//! CI uses loopback only. The ignored direct test also accepts an explicit
//! physical peer through a local, isolated controller. No device discovery.
//! Panel interaction tests only inspect in-memory labels. No invitations,
//! keys or screenshots are saved by these sessions.
use super::*;
#[cfg(test)]
mod handoff;
#[cfg(test)]
mod idle;
#[cfg(test)]
mod place_stroke;
#[cfg(test)]
mod policy_cross;
pub(crate) mod process;
#[cfg(test)]
mod refused_history;
#[cfg(test)]
mod rejoin_offer;
#[cfg(test)]
mod simultaneous;
use mousedraw_canvas::{Brush, Depth, Editor, InkPoint, StrokeSpec, Tool};
use std::{path::PathBuf, thread};

fn scene(android: bool) -> Desk {
    let mut d = Desk::new(PathBuf::new(), android, None);
    d.editor = Editor::new(Document::new(96, 72, Depth::Sixteen).unwrap());
    d.lan.open = true;
    d
}
#[cfg(test)]
pub(super) fn poll(desks: &mut [Desk], done: impl Fn(&[Desk]) -> bool) {
    let start = Instant::now();
    loop {
        for d in desks.iter_mut() {
            d.tick_lan();
        }
        if done(desks) {
            return;
        }
        if start.elapsed() > Duration::from_secs(18) {
            for d in desks.iter() {
                if let Some(s) = &d.lan.session {
                    eprintln!(
                        "host {} online {} rev {} pending {} epoch {}/{} seen {} local fork {}",
                        s.host,
                        s.status.connected,
                        s.status.stats.revision,
                        s.status.stats.pending,
                        s.epoch,
                        s.status.serial,
                        s.seen,
                        s.status.local_conflict
                    );
                } else {
                    eprintln!("no active session");
                }
            }
            panic!("workbench collaboration timed out");
        }
        thread::sleep(Duration::from_millis(5));
    }
}
fn state(d: &Desk) -> &Status {
    &d.lan.session.as_ref().unwrap().status
}
#[cfg(test)]
fn connected(n: usize, policy: Policy) -> Vec<Desk> {
    connected_at(n, policy, None)
}
#[cfg(test)]
pub(super) fn connected_at(
    n: usize,
    policy: Policy,
    folder: Option<&std::path::Path>,
) -> Vec<Desk> {
    connected_with(n,policy,folder,None)
}

#[cfg(test)]
fn connected_with(n:usize, policy:Policy, folder:Option<&std::path::Path>, host:Option<Document>)->Vec<Desk>{
    let mut desks: Vec<_> = (0..=n).map(|i| scene(i != 0)).collect();
    if let Some(doc)=host{desks[0].editor=Editor::new(doc);}
    desks[0].lan.route = Some(IpAddr::from([127, 0, 0, 1]));
    desks[0].lan.policy = policy;
    desks[0].start_lan(true).unwrap();
    poll(&mut desks, |d| !d[0].lan.invitation.is_empty());
    let pass = desks[0].lan.invitation.clone();
    for d in &mut desks[1..] {
        if let Some(dir) = folder {
            d.data = dir.to_path_buf();
        }
        d.lan.policy = policy;
        d.lan.pairing(Some(pass.to_string()));
        d.start_lan(false).unwrap();
        assert!(d.lan.key.is_empty());
    }
    poll(&mut desks, |d| {
        state(&d[0]).connected == n
            && d[1..]
                .iter()
                .all(|a| a.lan.key().is_some() && state(a).connected == 1)
    });
    desks
}
fn ink(d: &mut Desk, y: f32, color: [u16; 4]) {
    ink_with_tool(d, Tool::Brush, y, color);
}
fn ink_with_tool(d: &mut Desk, tool: Tool, y: f32, color: [u16; 4]) {
    let spec = StrokeSpec {
        tool,
        brush: Brush {
            size: 6.,
            hardness: 1.,
            stabilization: 0.,
            ..Brush::default()
        },
        color,
        seed: 17,
    };
    assert!(
        d.paint
            .start(&mut d.editor, spec, InkPoint::new(12., y, 1., 0))
    );
    d.paint
        .point(&mut d.editor, InkPoint::new(48., y, 1., 5000));
    d.paint.release_at(
        &mut d.editor,
        InkPoint::new(80., y, 1., 10000),
        Instant::now(),
    );
    d.finish_ink();
    d.submit_lan();
}
#[cfg(test)]
fn converged(ds: &[Desk], revision: u64) -> bool {
    ds.iter()
        .all(|d| state(d).stats.revision == revision && state(d).stats.pending == 0)
        && ds.iter().all(|d| {
            mousedraw_delta::digest(d.editor.doc()).unwrap()
                == mousedraw_delta::digest(ds[0].editor.doc()).unwrap()
        })
}
const RED: [u16; 4] = [65535, 0, 0, 65535];
const GREEN: [u16; 4] = [0, 65535, 0, 65535];
#[test]
fn host_and_two_tablets_draw_in_one_page_then_undo_without_erasing_peers() {
    let mut d = connected(2, Default::default());
    ink(&mut d[1], 15., RED);
    ink(&mut d[0], 34., GREEN);
    ink(&mut d[2], 54., RED);
    poll(&mut d, |ds| converged(ds, 3));
    for y in [15, 34, 54] {
        assert!(d[0].editor.doc().active_layer().pixels.pixel(44, y)[3] > 0);
    }
    d[1].undo();
    poll(&mut d, |ds| converged(ds, 4));
    assert_eq!(
        d[2].editor.doc().active_layer().pixels.pixel(44, 15),
        [0; 4]
    );
    assert_eq!(d[2].editor.doc().active_layer().pixels.pixel(44, 34), GREEN);
    d[1].redo();
    poll(&mut d, |ds| converged(ds, 5));
    assert_eq!(d[0].editor.doc().active_layer().pixels.pixel(44, 15), RED);
}
#[test]
fn reconnect_during_offline_paint_keeps_the_existing_copy_and_reconciles_once() {
    let mut d = connected(1, Default::default());
    let key = d[1].projects.current.key;
    assert!(d[1].lan.command(Cmd::Break));
    poll(&mut d, |ds| {
        state(&ds[1]).connected == 0 && state(&ds[0]).connected == 0
    });
    ink(&mut d[1], 23., GREEN);
    ink(&mut d[0], 48., RED);
    poll(&mut d, |ds| converged(ds, 2));
    assert_eq!(d[1].projects.current.key, key);
    assert_eq!(d[1].editor.doc().active_layer().pixels.pixel(44, 23), GREEN);
    assert_eq!(d[0].editor.doc().active_layer().pixels.pixel(44, 48), RED);
    assert!(state(&d[0]).stats.retries > 0);
}

#[test]
fn reconnect_keeps_a_new_mask_stroke_safe_from_the_other_devices_clear_undo() {
    for (depth, owner) in [(Depth::Eight, 0usize), (Depth::Sixteen, 1)] {
        let other = 1 - owner;
        let mut editor = Editor::new(Document::new(257, 96, depth).unwrap());
        editor.add_mask(true).unwrap();
        let mut ds = connected_with(1, Policy::default(), None, Some(editor.doc().clone()));
        for d in &mut ds {
            assert!(d.editor.edit_mask(true));
        }
        ds[owner].editor.clear_layer().unwrap();
        poll(&mut ds, |ds| converged(ds, 1) && state(&ds[owner]).history == [1, 0]);
        assert!(ds[1].lan.command(Cmd::Break));
        poll(&mut ds, |ds| ds.iter().all(|d| state(d).connected == 0));
        ink(&mut ds[other], 27., [u16::MAX; 4]);
        poll(&mut ds, |ds| converged(ds, 2) && state(&ds[other]).history == [1, 0]);
        let shared = mousedraw_delta::digest(ds[other].editor.doc()).unwrap();

        // The original clear involved no explicit pages. Its undo must
        // not leave a black 128-pixel square behind the new white line.
        ds[owner].undo();
        poll(&mut ds, |ds| ds[owner].lan.hint.contains("本次未撤销")
            || state(&ds[owner]).stats.revision > 2);
        assert!(ds[owner].lan.hint.contains("本次未撤销"));
        assert!(converged(&ds, 2));
        for d in &ds {
            assert_eq!(state(d).history, [1, 0]);
            assert_eq!(mousedraw_delta::digest(d.editor.doc()).unwrap(), shared);
            let layer = d.editor.doc().active_layer();
            assert!(d.editor.doc().edit_mask && layer.pixels.is_empty());
            assert_eq!(layer.mask_default, 0);
            assert!(layer.mask.as_ref().unwrap().pixel(79, 27)[3] > 0);
        }
        ds[other].undo();
        poll(&mut ds, |ds| converged(ds, 3));
        ds[owner].undo();
        poll(&mut ds, |ds| converged(ds, 4));
        assert_eq!(ds[other].editor.doc().active_layer().mask_default, u16::MAX);
        ds[owner].redo();
        poll(&mut ds, |ds| converged(ds, 5));
        assert_eq!(ds[other].editor.doc().active_layer().mask_default, 0);
    }
}

#[test]
fn manual_mode_holds_edits_until_requested_and_pc_assist_is_explicit_and_separate() {
    let mut d = connected(
        1,
        Policy {
            mode: Mode::Manual,
            seconds: 1,
        },
    );
    ink(&mut d[1], 20., RED);
    poll(&mut d, |ds| state(&ds[1]).stats.pending > 0);
    assert_eq!(d[0].editor.doc().stored_tiles(), 0);
    assert!(!state(&d[1]).allowed);
    assert!(d[1].lan.command(Cmd::Sync));
    poll(&mut d, |ds| converged(ds, 1));
    assert!(d[0].lan.command(Cmd::Permit(true)));
    poll(&mut d, |ds| state(&ds[1]).allowed);
    assert!(d[1].lan.command(Cmd::Compute(1, Task::Double)));
    poll(&mut d, |ds| ds[1].lan.product.is_some());
    let (_, result) = d[1].lan.product.take().unwrap();
    assert_eq!(result.dimensions(), [192, 144]);
    assert!(result.active_layer().pixels.pixel(92, 40)[3] > 0);
    assert!(converged(&d, 1));
    assert!(d[0].lan.command(Cmd::Permit(false)));
    poll(&mut d, |ds| !state(&ds[1]).allowed);
}
#[test]
fn stale_network_snapshot_does_not_replace_unreported_pen_motion_or_another_tab() {
    let mut d = connected(1, Default::default());
    let shared = d[1].projects.current.key;
    let spec = StrokeSpec {
        tool: Tool::Brush,
        brush: Brush {
            size: 8.,
            ..Brush::default()
        },
        color: RED,
        seed: 12,
    };
    {
        let s = &mut d[1];
        assert!(
            s.paint
                .start(&mut s.editor, spec, InkPoint::new(25., 20., 1., 0))
        );
    }
    ink(&mut d[0], 48., GREEN);
    poll(&mut d, |ds| {
        ds[1].lan.session.as_ref().unwrap().received.is_some()
    });
    assert!(d[1].editor.drawing());
    d[1].finish_ink();
    poll(&mut d, |ds| converged(ds, 2));
    d[1].open_generated(Document::new(23, 17, Depth::Eight).unwrap(), "local".into());
    assert!(!d[1].paint.sharing);
    ink(&mut d[0], 63., RED);
    poll(&mut d, |ds| state(&ds[1]).stats.revision == 3);
    assert_eq!(d[1].editor.doc().dimensions(), [23, 17]);
    assert_eq!(d[1].editor.doc().stored_tiles(), 0);
    assert_eq!(
        d[1].project_editor(shared)
            .unwrap()
            .doc()
            .active_layer()
            .pixels
            .pixel(44, 63),
        RED
    );
}
#[test]
fn small_packets_are_checked_and_once_interval_and_continuous_policies_are_distinct() {
    use packet::{Link, Note};
    assert!(Note::decode(&[1; 513]).is_err());
    assert!(Note::decode(br#"{"Point":[8,[500000,1]]}"#).is_err());
    for mode in [
        Mode::Once,
        Mode::Manual,
        Mode::Interval,
        Mode::Stroke,
        Mode::Live,
    ] {
        let mut link = Link::new(1, Policy { mode, seconds: 1 }, 8 << 20);
        link.forced = false;
        let then = Instant::now();
        assert_eq!(
            link.activate(then),
            matches!(mode, Mode::Stroke | Mode::Live)
        );
        assert_eq!(
            link.activate(then + Duration::from_secs(2)),
            matches!(mode, Mode::Stroke | Mode::Live | Mode::Interval)
        );
    }
}
#[test]
fn receive_then_undo_is_opt_in_and_closing_a_shared_project_requires_a_choice() {
    let mut d = connected(
        1,
        Policy {
            mode: Mode::Stroke,
            seconds: 1,
        },
    );
    assert!(d[0].lan.command(Cmd::Personal(true)));
    // Wait for a round trip through the same ordered command channel.
    assert!(d[0].lan.command(Cmd::Permit(true)));
    poll(&mut d, |ds| state(&ds[1]).allowed);
    ink(&mut d[1], 31., GREEN);
    poll(&mut d, |ds| {
        converged(ds, 1) && state(&ds[0]).history[0] > 0
    });
    d[0].undo();
    poll(&mut d, |ds| converged(ds, 2));
    assert_eq!(
        d[0].editor.doc().active_layer().pixels.pixel(33, 31),
        [0; 4]
    );
    d[0].prompt_close(true);
    assert_eq!(d[0].lan.closing, Some(true));
    assert!(d[0].lan.open && d[0].lan.stop_confirm);
    assert!(d[0].requests.is_empty());
    d[0].lan.hide();
    assert!(d[0].lan.active() && d[0].lan.closing.is_none());
}
#[test]
fn overlapping_nonstroke_conflict_retains_one_original_until_explicit_resolution() {
    let mut d = connected(
        1,
        Policy {
            mode: Mode::Manual,
            seconds: 1,
        },
    );
    for (dev, c) in [RED, GREEN].into_iter().enumerate() {
        d[dev]
            .editor
            .edit("pixel", |doc| {
                doc.active_mut().pixels.row_mut(9, 10, 96)[0] = c;
                Ok(())
            })
            .unwrap();
        d[dev].submit_lan();
    }
    poll(&mut d, |ds| {
        state(&ds[0]).stats.revision == 1 && state(&ds[1]).stats.pending > 0
    });
    assert!(d[1].lan.command(Cmd::Sync));
    poll(&mut d, |ds| {
        state(&ds[1]).local_conflict && state(&ds[1]).stats.revision == 1
    });
    assert_eq!(d[0].editor.doc().active_layer().pixels.pixel(9, 10), RED);
    assert_eq!(d[1].editor.doc().active_layer().pixels.pixel(9, 10), GREEN);
    let original = d[1].projects.current.key;
    assert!(d[1].lan.command(Cmd::Fork));
    poll(&mut d, |ds| ds[1].projects.current.key != original);
    assert_eq!(d[1].editor.doc().active_layer().pixels.pixel(9, 10), GREEN);
    assert!(d[1].editor.unsaved());
    poll(&mut d, |ds| {
        !state(&ds[1]).local_conflict && state(&ds[1]).stats.pending == 0
    });
    assert_eq!(
        d[1].project_editor(original)
            .unwrap()
            .doc()
            .active_layer()
            .pixels
            .pixel(9, 10),
        RED
    );
}
#[test]
fn cadence_once_reconnects_without_a_second_copy_and_timer_begins_a_new_exchange() {
    let mut d = connected(
        1,
        Policy {
            mode: Mode::Once,
            seconds: 1,
        },
    );
    ink(&mut d[0], 13., GREEN);
    poll(&mut d, |ds| state(&ds[0]).stats.revision == 1);
    assert_eq!(d[1].editor.doc().stored_tiles(), 0);
    assert!(d[1].lan.command(Cmd::Policy(Policy {
        mode: Mode::Interval,
        seconds: 1
    })));
    poll(&mut d, |ds| converged(ds, 1));
    let key = d[1].projects.current.key;
    assert!(d[1].lan.command(Cmd::Break));
    poll(&mut d, |ds| state(&ds[1]).connected == 0);
    poll(&mut d, |ds| state(&ds[1]).connected == 1);
    assert_eq!(d[1].projects.current.key, key);
}
