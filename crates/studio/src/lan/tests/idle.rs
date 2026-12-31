//! Count collaboration-loop turns, independent of OS thread counters.
//! The end-to-end wait includes the count probes and any real heartbeats.
use super::*;

fn turns(desk: &Desk) -> u64 {
    let (tx, rx) = mpsc::channel();
    desk.lan
        .session
        .as_ref()
        .unwrap()
        .action(Cmd::PumpCount(tx))
        .unwrap();
    rx.recv_timeout(Duration::from_secs(3)).unwrap()
}

#[test]
#[ignore = "two-second paired idle window on encrypted loopback"]
fn synthetic_connected_idle() {
    let mut desks = connected(1, Policy::default());
    poll(&mut desks, |d| converged(d, 0));
    thread::sleep(Duration::from_millis(300));
    let before = [turns(&desks[0]), turns(&desks[1])];
    let start = Instant::now();
    thread::sleep(Duration::from_secs(2));
    let host = turns(&desks[0]).wrapping_sub(before[0]);
    let guest = turns(&desks[1]).wrapping_sub(before[1]);
    println!(
        "measurement connected_idle elapsed_us={} host_turns={host} guest_turns={guest}",
        start.elapsed().as_micros()
    );
    // Neither end may lose the first edit arriving after an idle wait.
    ink(&mut desks[1], 28., RED);
    poll(&mut desks, |d| converged(d, 1));
    assert_eq!(desks[0].lan.session.as_ref().unwrap().status.connected, 1);
}
