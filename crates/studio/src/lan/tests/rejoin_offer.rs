//! A real tablet worker and a synthetic authority on encrypted loopback.
//! Deliver the host's document receipt and its opening policy in separate
//! reads. A pong fences earlier offers without depending on a sleep window.
use super::*;
use crate::lan::packet::{DATA, Link, Note, SIGNAL};
use mousedraw_wire::{Endpoint, Event};

const BUDGET: usize = 32 << 20;
const FENCE: u64 = 513;

fn next(server: &Endpoint) -> Event {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if let Some(event) = server.try_recv() {
            return event;
        }
        assert!(Instant::now() < deadline, "missing loopback event");
        thread::sleep(Duration::from_millis(2));
    }
}

fn receive(server: &Endpoint, link: &mut Link, host: &mut Authority) -> Option<Note> {
    let Event::Message { peer, bytes } = next(server) else {
        panic!("expected an ordered packet");
    };
    assert_eq!(peer, link.id);
    match bytes[0] {
        DATA => {
            if let Some(msg) = link.decoder.push(&bytes[1..]).unwrap() {
                if let Some(id) = link.device {
                    assert_eq!(msg.device(), id);
                } else {
                    assert!(msg.is_handshake());
                    link.device = Some(msg.device());
                }
                host.receive(msg.device(), msg).unwrap();
            }
            None
        }
        SIGNAL => Some(Note::decode(&bytes[1..]).unwrap()),
        _ => panic!("unexpected service on the isolated connection"),
    }
}

fn document_reply(server: &Endpoint, link: &mut Link, host: &mut Authority) {
    let messages = host.drain(link.device.unwrap());
    assert!(!messages.is_empty());
    for msg in messages {
        link.send(&msg, BUDGET).unwrap();
    }
    link.flush(server).unwrap();
    assert_eq!(link.bytes, 0);
}

fn handshake(server: &Endpoint, host: &mut Authority, policy: Policy) -> Link {
    let Event::Connected { peer } = next(server) else {
        panic!("expected loopback connection");
    };
    let mut link = Link::new(peer, policy, BUDGET);
    assert!(receive(server, &mut link, host).is_none());
    let Some(Note::Policy(tablet)) = receive(server, &mut link, host) else {
        panic!("missing tablet policy");
    };
    assert_eq!(tablet.mode, Mode::Live);
    assert_eq!(policy.at_join(tablet), policy);
    document_reply(server, &mut link, host);
    link
}

fn announce(server: &Endpoint, link: &mut Link) {
    link.signal(Note::Assist(false)).unwrap();
    link.signal(Note::Folder(false)).unwrap();
    if link.policy.mode == Mode::Manual {
        link.send_policy(link.policy, true).unwrap();
    }
    link.signal(Note::PlaceReady).unwrap();
    link.signal(Note::Ping(FENCE)).unwrap();
    link.flush(server).unwrap();
    assert_eq!(link.bytes, 0);
}

fn through_pong(server: &Endpoint, link: &mut Link, host: &mut Authority) {
    let start = Instant::now();
    while !matches!(receive(server, link, host), Some(Note::Pong(FENCE))) {
        assert!(start.elapsed() < Duration::from_secs(15));
    }
}

#[test]
fn a_split_manual_confirmation_does_not_publish_the_tablets_last_offline_stroke() {
    let mut server = Endpoint::listen("127.0.0.1:0".parse().unwrap()).unwrap();
    let doc = Document::new(96, 72, Depth::Sixteen).unwrap();
    let mut host = Authority::new(9, 1, doc, BUDGET).unwrap();
    let mut ds = [scene(true)];
    ds[0].lan.pairing(server.take_invitation());
    ds[0].start_lan(false).unwrap();
    let mut first = handshake(&server, &mut host, Policy::default());
    announce(&server, &mut first);
    through_pong(&server, &mut first, &mut host);
    let device = first.device.unwrap();
    let start = Instant::now();
    while host.acknowledged(device) != Some(0) {
        assert!(start.elapsed() < Duration::from_secs(15));
        let _ = receive(&server, &mut first, &mut host);
    }
    poll(&mut ds, |d| {
        d[0].lan.key().is_some() && state(&d[0]).handoff.eligible.len() == 1
    });
    let original = ds[0].projects.current.key;

    host.disconnect(device);
    server.disconnect(first.id);
    loop {
        match next(&server) {
            Event::Message { peer, .. } if peer == first.id => {}
            Event::Disconnected { peer, .. } if peer == first.id => break,
            _ => panic!("unexpected event on the old link"),
        }
    }
    // The tablet may have retried the transport already, but no host reply
    // can arrive until we explicitly process its next hello below.
    poll(&mut ds, |d| state(&d[0]).connected == 0);
    ink(&mut ds[0], 29., RED);
    poll(&mut ds, |d| state(&d[0]).stats.pending == 1);
    let before = state(&ds[0]).received;
    let manual = Policy { mode: Mode::Manual, ..Policy::default() };
    let mut link = handshake(&server, &mut host, manual);
    assert_eq!(link.device, Some(device));
    assert_ne!(first.id, link.id);

    // The worker publishes its byte count after pumping the link. Only
    // the receipt for the unchanged revision has been sent so far.
    poll(&mut ds, |d| state(&d[0]).received > before);
    announce(&server, &mut link);
    through_pong(&server, &mut link, &mut host);
    poll(&mut ds, |d| d[0].lan.policy.mode == Mode::Manual);
    assert_eq!(host.revision(), 0, "tablet sent an offer before permission");
    assert!(host.doc().current_plane().is_empty());
    assert_eq!(ds[0].projects.current.key, original);
    assert_eq!(ds[0].editor.doc().current_plane().pixel(44, 29), RED);
    assert_eq!(state(&ds[0]).stats.pending, 1);

    assert!(ds[0].lan.command(Cmd::Sync));
    let start = Instant::now();
    while host.revision() == 0 {
        assert!(start.elapsed() < Duration::from_secs(15));
        let _ = receive(&server, &mut link, &mut host);
    }
    assert_eq!(host.revision(), 1);
    document_reply(&server, &mut link, &mut host);
    poll(&mut ds, |d| converged(d, 1));
    assert_eq!(host.doc().current_plane().pixel(44, 29), RED);
    assert_eq!(
        mousedraw_delta::digest(host.doc()).unwrap(),
        mousedraw_delta::digest(ds[0].editor.doc()).unwrap()
    );
}

fn fence(server: &Endpoint, link: &mut Link, host: &mut Authority) {
    link.signal(Note::Ping(FENCE)).unwrap();
    link.flush(server).unwrap();
    assert_eq!(link.bytes, 0);
    through_pong(server, link, host);
}

fn change_while_ui_stalled(initial: Policy, latest: Policy) {
    let mut server = Endpoint::listen("127.0.0.1:0".parse().unwrap()).unwrap();
    let doc = Document::new(96, 72, Depth::Sixteen).unwrap();
    let mut host = Authority::new(9, 1, doc, BUDGET).unwrap();
    let mut ds = [scene(true)];
    ds[0].lan.pairing(server.take_invitation());
    ds[0].start_lan(false).unwrap();
    let mut link = handshake(&server, &mut host, initial);
    announce(&server, &mut link);
    through_pong(&server, &mut link, &mut host);
    let device = link.device.unwrap();
    let start = Instant::now();
    while host.acknowledged(device) != Some(0) {
        assert!(start.elapsed() < Duration::from_secs(15));
        let _ = receive(&server, &mut link, &mut host);
    }
    poll(&mut ds, |d| {
        d[0].lan.key().is_some() && state(&d[0]).handoff.eligible.len() == 1
            && d[0].lan.policy == initial
    });
    assert!(!state(&ds[0]).allowed);

    // Stop polling the UI. Each Assist requests a status containing a new
    // byte count. Awaiting its pong before the next request forces separate
    // pump turns, filling all 24 reply slots even if policies are coalesced.
    for _ in 0..25 {
        link.signal(Note::Assist(false)).unwrap();
        fence(&server, &mut link, &mut host);
    }
    // Only the status after the final policy can contain the true marker.
    link.signal(Note::Policy(latest)).unwrap();
    link.signal(Note::Assist(true)).unwrap();
    fence(&server, &mut link, &mut host);
    poll(&mut ds, |d| state(&d[0]).allowed);
    let displayed = ds[0].lan.policy;
    let minutes = ds[0].lan.minutes;

    // Check actual transmission independently of the panel's selection.
    // This pump has processed the local edit but the synthetic authority
    // has not acknowledged anything yet.
    ink(&mut ds[0], 31., RED);
    poll(&mut ds, |d| state(&d[0]).stats.pending == 1);
    fence(&server, &mut link, &mut host);
    assert_eq!(ds[0].editor.doc().current_plane().pixel(44, 31), RED);
    if latest.mode == Mode::Manual {
        assert_eq!(host.revision(), 0, "manual pause did not stop automatic upload");
        assert!(host.doc().current_plane().is_empty());
        assert!(ds[0].lan.command(Cmd::Sync));
        let start = Instant::now();
        while host.revision() == 0 {
            assert!(start.elapsed() < Duration::from_secs(15));
            let _ = receive(&server, &mut link, &mut host);
        }
    }
    assert_eq!(host.revision(), 1);
    assert_eq!(host.doc().current_plane().pixel(44, 31), RED);
    document_reply(&server, &mut link, &mut host);
    poll(&mut ds, |d| converged(d, 1));
    assert_eq!(
        mousedraw_delta::digest(host.doc()).unwrap(),
        mousedraw_delta::digest(ds[0].editor.doc()).unwrap()
    );
    assert_eq!(displayed, latest, "the resumed panel showed the previous policy");
    assert_eq!(minutes, latest.seconds % 60 == 0);
    assert_eq!(ds[0].lan.policy, latest);
}

#[test]
fn full_reply_channel_cannot_hide_a_live_upload_behind_a_manual_label() {
    change_while_ui_stalled(
        Policy { mode: Mode::Manual, seconds: 37 },
        Policy { mode: Mode::Live, seconds: 120 },
    );
}

#[test]
fn full_reply_channel_keeps_the_latest_manual_pause_and_holds_the_next_stroke() {
    change_while_ui_stalled(
        Policy::default(),
        Policy { mode: Mode::Manual, seconds: 37 },
    );
}
