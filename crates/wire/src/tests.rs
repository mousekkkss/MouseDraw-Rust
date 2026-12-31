//! Integration tests use only local loopback sockets, random per-test
//! invitations, synthetic messages and ephemeral ports. No discovery.

use super::*;
use std::{
    net::TcpStream,
    time::{Duration, Instant},
};

fn host() -> (Endpoint, Zeroizing<String>) {
    let mut server = Endpoint::listen("127.0.0.1:0".parse().unwrap()).unwrap();
    let code = Zeroizing::new(server.take_invitation().unwrap());
    assert!(server.take_invitation().is_none());
    (server, code)
}

fn next(endpoint: &Endpoint) -> Event {
    let until = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(event) = endpoint.try_recv() {
            return event;
        }
        assert!(Instant::now() < until, "timed out awaiting loopback event");
        thread::sleep(Duration::from_millis(3));
    }
}

fn connected(endpoint: &Endpoint) -> Peer {
    match next(endpoint) {
        Event::Connected { peer } => peer,
        Event::Failed(e) => panic!("unexpected connection failure: {e}"),
        _ => panic!("expected a new connection"),
    }
}

fn message(endpoint: &Endpoint, expected: Peer, original: &[u8]) {
    match next(endpoint) {
        Event::Message { peer, bytes } => {
            assert_eq!(peer, expected);
            assert_eq!(bytes.len(), original.len());
            assert!(bytes == original);
        }
        Event::Disconnected { reason, .. } => panic!("unexpected disconnect: {reason}"),
        _ => panic!("expected an application message"),
    }
}

fn offline(endpoint: &Endpoint, old: Peer) {
    assert!(matches!(next(endpoint), Event::Disconnected { peer, .. } if peer == old));
}

#[test]
fn idle_consumer_is_woken_for_connections_data_and_disconnect() {
    use std::{sync::mpsc::sync_channel, task::{Context, Poll, Wake, Waker}};
    struct Signal(std::sync::mpsc::SyncSender<()>);
    impl Wake for Signal {
        fn wake(self: Arc<Self>) {
            let _ = self.0.try_send(());
        }
    }
    let (server, code) = host();
    let (tx, rx) = sync_channel(1);
    let waker = Waker::from(Arc::new(Signal(tx)));
    let poll = || server.poll_recv(&mut Context::from_waker(&waker));
    let wait = || {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            rx.recv_timeout(deadline.saturating_duration_since(Instant::now())).unwrap();
            if let Poll::Ready(event) = poll() {
                return event.unwrap();
            }
        }
    };
    assert!(poll().is_pending());
    let client = Endpoint::connect(&code).unwrap();
    let outbound = connected(&client);
    let Event::Connected { peer } = wait() else { panic!("missing connection") };
    assert!(poll().is_pending());
    client.send(outbound, vec![7, 11]).unwrap();
    assert!(matches!(wait(), Event::Message { peer: id, bytes } if id == peer && bytes == [7,11]));
    assert!(poll().is_pending());
    client.disconnect(outbound);
    assert!(matches!(wait(), Event::Disconnected { peer: id, .. } if id == peer));
}

#[test]
fn two_clients_keep_independent_bidirectional_queues_and_fifo_order() {
    let (server, code) = host();
    let mut first = Endpoint::connect(&code).unwrap();
    assert!(first.take_invitation().is_none());
    let a = connected(&server);
    let host_a = connected(&first);
    let second = Endpoint::connect(&code).unwrap();
    let b = connected(&server);
    let host_b = connected(&second);
    assert_ne!(a, b);
    assert!(first.reconnect().is_err());
    assert!(server.reconnect().is_err());

    first.send(host_a, b"first".to_vec()).unwrap();
    first.send(host_a, b"second".to_vec()).unwrap();
    second.send(host_b, b"other".to_vec()).unwrap();
    server.send(a, vec![]).unwrap();
    server.send(b, vec![41, 42]).unwrap();
    message(&first, host_a, &[]);
    message(&second, host_b, &[41, 42]);
    let mut from_a = vec![];
    let mut from_b = vec![];
    for _ in 0..3 {
        let Event::Message { peer, bytes } = next(&server) else {
            panic!()
        };
        if peer == a {
            from_a.push(bytes);
        } else {
            assert_eq!(peer, b);
            from_b.push(bytes);
        }
    }
    assert_eq!(from_a, [b"first".to_vec(), b"second".to_vec()]);
    assert_eq!(from_b, [b"other".to_vec()]);
}

#[test]
fn large_binary_frames_reassemble_in_both_directions_before_the_next_message() {
    let (server, code) = host();
    let tablet = Endpoint::connect(&code).unwrap();
    let a = connected(&server);
    let b = connected(&tablet);
    let snapshot: Vec<_> = (0..1_048_927).map(|i| (i % 239) as u8).collect();
    let stroke: Vec<_> = (0..139_113).map(|i| (i % 251) as u8).collect();
    server.send(a, snapshot.clone()).unwrap();
    tablet.send(b, stroke.clone()).unwrap();
    server.send(a, vec![5]).unwrap();
    tablet.send(b, vec![7]).unwrap();
    message(&tablet, b, &snapshot);
    message(&server, a, &stroke);
    message(&tablet, b, &[5]);
    message(&server, a, &[7]);
}

#[test]
fn wrong_credential_never_announces_a_peer_or_exposes_the_invitation() {
    let (server, code) = host();
    let other = Access::fresh(server.local_addr().unwrap())
        .unwrap()
        .invitation();
    let rejected = Endpoint::connect(&other).unwrap();
    let Event::Failed(reason) = next(&rejected) else {
        panic!("invalid pairing accepted")
    };
    assert!(!reason.contains(code.as_str()) && !reason.contains(other.as_str()));
    assert!(server.try_recv().is_none());
    let valid = Endpoint::connect(&code).unwrap();
    let peer = connected(&server);
    let host = connected(&valid);
    valid.send(host, vec![31]).unwrap();
    message(&server, peer, &[31]);
}

#[test]
fn interrupted_connections_get_new_ids_and_only_explicit_reconnect() {
    let (server, code) = host();
    let tablet = Endpoint::connect(&code).unwrap();
    let old_server = connected(&tablet);
    let old_client = connected(&server);
    server.disconnect(old_client);
    offline(&server, old_client);
    offline(&tablet, old_server);
    assert!(matches!(
        tablet.send(old_server, vec![1]),
        Err(SendError::Offline(_))
    ));
    assert!(server.try_recv().is_none());
    tablet.reconnect().unwrap();
    let server_id = connected(&tablet);
    let tablet_id = connected(&server);
    assert_ne!(server_id, old_server);
    assert_ne!(tablet_id, old_client);
    assert!(server.send(old_client, vec![]).is_err());
    tablet.send(server_id, vec![3]).unwrap();
    message(&server, tablet_id, &[3]);
}

#[test]
fn stalled_handshake_does_not_block_a_second_peer_or_shutdown() {
    let (server, code) = host();
    let silent = TcpStream::connect(server.local_addr().unwrap()).unwrap();
    let tablet = Endpoint::connect(&code).unwrap();
    let a = connected(&server);
    let b = connected(&tablet);
    tablet.send(b, vec![59]).unwrap();
    message(&server, a, &[59]);
    let started = Instant::now();
    server.stop();
    server.stop();
    assert!(started.elapsed() < Duration::from_secs(3));
    assert!(matches!(
        server.send(a, vec![7]),
        Err(SendError::Offline(_))
    ));
    offline(&tablet, b);
    drop(silent);
    tablet.stop();
    assert!(tablet.reconnect().is_err());
}

#[test]
fn stop_releases_the_listening_port_and_reopening_rotates_the_secret() {
    let (server, old) = host();
    let address = server.local_addr().unwrap();
    server.stop();
    let mut reopened = Endpoint::listen(address).unwrap();
    let new = Zeroizing::new(reopened.take_invitation().unwrap());
    assert!(old.as_str() != new.as_str());
    let stale = Endpoint::connect(&old).unwrap();
    assert!(matches!(next(&stale), Event::Failed(_)));
    let current = Endpoint::connect(&new).unwrap();
    connected(&current);
    connected(&reopened);
}

#[test]
fn backpressure_returns_the_owned_buffer_without_losing_the_next_valid_message() {
    let (server, code) = host();
    let tablet = Endpoint::connect(&code).unwrap();
    let a = connected(&server);
    let b = connected(&tablet);
    let saturation = lock(&server.shared.routes)[&a]
        .quota
        .try_acquire(quota::PER_PEER)
        .unwrap();
    let body = vec![20, 21, 22];
    let address = body.as_ptr();
    let Err(SendError::Busy(returned)) = server.send(a, body) else {
        panic!()
    };
    assert_eq!(address, returned.as_ptr());
    drop(saturation);
    let huge = vec![0; MAX_MESSAGE + 1];
    assert!(matches!(server.send(a, huge), Err(SendError::Oversize(_))));
    server.send(a, returned).unwrap();
    message(&tablet, b, &[20, 21, 22]);
}

#[test]
fn ipv6_loopback_round_trip() {
    let mut server = Endpoint::listen("[::1]:0".parse().unwrap()).unwrap();
    let code = Zeroizing::new(server.take_invitation().unwrap());
    let tablet = Endpoint::connect(&code).unwrap();
    let peer = connected(&server);
    let host = connected(&tablet);
    tablet.send(host, vec![1, 2, 3]).unwrap();
    message(&server, peer, &[1, 2, 3]);
}
