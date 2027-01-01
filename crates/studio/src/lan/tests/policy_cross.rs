//! The mandatory policy packet also advertises handoff support. It can
//! arrive from an untouched, default tablet or from a reconnecting one.
//! Neither is a user request to start publishing the desktop's edits.
use super::*;

fn selected(mode: Mode) -> Policy {
    Policy { mode, ..Policy::default() }
}

fn settled(ds: &[Desk], revision: u64) -> bool {
    converged(ds, revision) && ds.iter().enumerate().all(|(i, d)| {
        let s = state(d);
        let expected = if i == 0 { ds.len() - 1 } else { 1 };
        s.connected == expected && s.handoff.eligible.len() == expected
            && s.conflict.is_none() && d.lan.key().is_some()
    })
}

fn join_default_tablet(mode: Mode) -> Vec<Desk> {
    let mut ds = vec![scene(false), scene(true)];
    ds[0].lan.route = Some(IpAddr::from([127, 0, 0, 1]));
    ds[0].lan.policy = selected(mode);
    ds[0].start_lan(true).unwrap();
    poll(&mut ds, |d| !d[0].lan.invitation.is_empty());
    let invite = ds[0].lan.invitation.to_string();
    assert_eq!(ds[1].lan.policy.mode, Mode::Live);
    ds[1].lan.pairing(Some(invite));
    ds[1].start_lan(false).unwrap();
    poll(&mut ds, |d| settled(d, 0) && d[1].lan.policy.mode == mode);
    ds
}

fn first_host_edit(ds: &mut [Desk]) {
    assert!(ds[1..].iter().all(|d| !state(d).allowed));
    ink(&mut ds[0], 19., RED);
    poll(ds, |d| state(&d[0]).stats.revision == 1);
    // The host reports the revision after pumping every link. A subsequent
    // control marker follows any released update on that same ordered
    // connection. No elapsed-time assumption, no compute job or file access.
    assert!(ds[0].lan.command(Cmd::Permit(true)));
    poll(ds, |d| d[1..].iter().all(|d| state(d).allowed));
    assert_eq!(ds[0].editor.doc().current_plane().pixel(44, 19), RED);
}

fn still_held(d: &Desk) {
    assert_eq!(state(d).stats.revision, 0, "desktop changed before explicit sync");
    assert_eq!(d.editor.doc().current_plane().pixel(44, 19), [0; 4]);
}

fn check_explicit_sync(ds: &mut [Desk]) {
    let guest = ds.last_mut().unwrap();
    still_held(guest);
    assert!(guest.lan.command(Cmd::Sync));
    poll(ds, |d| settled(d, 1));
    assert!(ds.iter().all(|d| d.editor.doc().current_plane().pixel(44, 19) == RED));
}

#[test]
fn a_default_tablet_does_not_enable_live_edits_on_a_manual_host() {
    let mut ds = join_default_tablet(Mode::Manual);
    first_host_edit(&mut ds);
    check_explicit_sync(&mut ds);
}

#[test]
fn the_initial_once_snapshot_is_not_consent_to_continue_streaming() {
    let mut ds = join_default_tablet(Mode::Once);
    first_host_edit(&mut ds);
    check_explicit_sync(&mut ds);
}

#[test]
fn a_reconnecting_tablet_cannot_restore_live_after_the_host_switched_offline() {
    let mut ds = connected(1, Policy::default());
    poll(&mut ds, |d| settled(d, 0));
    let old_peer = state(&ds[0]).devices[0];
    let original = ds[1].projects.current.key;

    // Pause delivery of an unchanged guest view. The guest worker must
    // publish it before handling the new connection, so no race with the
    // short automatic reconnect timer can turn this into an online switch.
    let inbox = ds[1].lan.session.as_ref().unwrap().inbox.clone();
    let guard = inbox.lock().unwrap();
    assert!(ds[1].lan.command(Cmd::Retry));
    assert!(ds[0].lan.command(Cmd::Break));
    poll(&mut ds, |d| state(&d[0]).connected == 0);
    ds[0].lan.policy = selected(Mode::Manual);
    assert!(ds[0].lan.command(Cmd::Policy(selected(Mode::Manual))));
    let (tx, rx) = mpsc::channel();
    assert!(ds[0].lan.command(Cmd::PumpCount(tx)));
    rx.recv_timeout(Duration::from_secs(3)).unwrap();
    drop(guard);

    poll(&mut ds, |d| settled(d, 0) && state(&d[0]).devices[0] != old_peer);
    assert_eq!(ds[1].projects.current.key, original);
    first_host_edit(&mut ds);
    check_explicit_sync(&mut ds);
}

#[test]
fn an_explicit_online_tablet_change_applies_to_that_link_only() {
    let mut ds = connected(2, selected(Mode::Manual));
    poll(&mut ds, |d| settled(d, 0));
    let first = &mut ds[1];
    first.lan.policy = selected(Mode::Live);
    assert!(first.lan.command(Cmd::Policy(selected(Mode::Live))));
    // The offer is queued after the intentional policy change and proves
    // the host received it before drawing. It does not move either camera.
    first.view = crate::View::new(first.editor.doc().dimensions());
    first.view.layout(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400., 600.)));
    first.send_place(state(first).handoff.eligible[0]).unwrap();
    poll(&mut ds, |d| !state(&d[0]).handoff.offers.is_empty());

    first_host_edit(&mut ds);
    poll(&mut ds, |d| state(&d[1]).stats.revision == 1
        && d[1].editor.doc().current_plane().pixel(44, 19) == RED);
    assert_eq!(ds[0].lan.policy.mode, Mode::Manual);
    poll(&mut ds, |d| {
        let modes = &state(&d[0]).device_policies;
        modes.len() == 1 && modes[0].1.mode == Mode::Live
    });
    check_explicit_sync(&mut ds);
}

#[test]
fn first_contact_preserves_either_pause_and_the_slower_timer() {
    let slow = Policy { mode: Mode::Interval, seconds: 45 };
    let fast = Policy { mode: Mode::Interval, seconds: 4 };
    for host in [selected(Mode::Live), selected(Mode::Stroke), slow, fast] {
        for pause in [selected(Mode::Once), selected(Mode::Manual)] {
            assert_eq!(host.at_join(pause), pause);
            assert_eq!(pause.at_join(host), pause);
        }
    }
    assert_eq!(slow.at_join(fast), slow);
    assert_eq!(fast.at_join(slow), slow);
    assert_eq!(selected(Mode::Live).at_join(selected(Mode::Stroke)), selected(Mode::Stroke));
    assert_eq!(fast.at_join(selected(Mode::Stroke)), fast);
}

#[test]
fn a_tablet_preselected_as_manual_remains_paused_on_a_live_host() {
    let mut ds = vec![scene(false), scene(true)];
    ds[0].lan.route = Some(IpAddr::from([127,0,0,1]));
    ds[0].start_lan(true).unwrap();
    poll(&mut ds, |d| !d[0].lan.invitation.is_empty());
    let invite = ds[0].lan.invitation.to_string();
    ds[1].lan.policy = selected(Mode::Manual);
    ds[1].lan.pairing(Some(invite));
    ds[1].start_lan(false).unwrap();
    poll(&mut ds, |d| settled(d, 0) && state(&d[0]).device_policies.len() == 1);
    assert_eq!(state(&ds[0]).device_policies[0].1.mode, Mode::Manual);
    first_host_edit(&mut ds);
    check_explicit_sync(&mut ds);
}
