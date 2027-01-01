//! A test-only role reversal for networks that block incoming desktop ports.
//! The production session carries the image, deltas and viewport over the
//! selected interface. A separate loopback control socket carries only the
//! one-use invitation and proof, never application frames. In the physical
//! case adb reverses that control socket only. No firewall changes.
use super::*;
use std::io::{BufRead, BufReader, Read};
use std::net::{Ipv4Addr, TcpListener, TcpStream};

const SERVER: &str = "lan::tests::process::direct::source_peer";

fn control(socket: TcpStream) -> BufReader<TcpStream> {
    // Windows may inherit FIONBIO from the polling listener. Both ends
    // use bounded blocking reads after accept, including the first invite.
    socket.set_nonblocking(false).unwrap();
    socket.set_read_timeout(Some(Duration::from_secs(45))).unwrap();
    socket.set_write_timeout(Some(Duration::from_secs(5))).unwrap();
    BufReader::new(socket)
}

fn line(input: &mut BufReader<TcpStream>) -> String {
    let mut text = String::new();
    let n = input.take(512).read_line(&mut text).unwrap();
    assert!(n < 512 && text.ends_with('\n'));
    text.truncate(text.trim_end().len());
    text
}

#[cfg_attr(test, test)]
#[cfg_attr(test, ignore = "controlled child only, never invoked by the UI")]
pub fn source_peer() {
    // The parent selects a single private interface of the already
    // authorized tablet. All hosted and ordinary desktop runs use loopback.
    let mut config = String::new();
    std::io::stdin().read_line(&mut config).unwrap();
    let mut fields = config.split_whitespace();
    assert!(fields.next() == Some("synthetic-direct-v1"));
    let port = fields.next().unwrap().parse::<u16>().unwrap();
    let ip = fields.next().unwrap().parse::<Ipv4Addr>().unwrap();
    assert!(fields.next().is_none());
    assert!(ip == Ipv4Addr::LOCALHOST || (cfg!(target_os="android") && ip.is_private()));
    let socket = TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, port).into(),
                                            Duration::from_secs(5)).unwrap();
    let mut channel = control(socket);
    let mut d = source(ip.into());
    let addr = d.lan.invitation.split('|').nth(1).unwrap().parse::<std::net::SocketAddr>().unwrap();
    assert!(addr.ip() == IpAddr::V4(ip));
    writeln!(channel.get_mut(), "{}", d.lan.invitation.as_str()).unwrap();
    let initial = play(&mut d, || false);
    let evidence = thread::spawn(move || {
        let confirmation = line(&mut channel);
        (channel, confirmation)
    });
    until(&mut d, "direct guest proof", |_| evidence.is_finished());
    let (mut channel, confirmation) = evidence.join().unwrap();
    assert!(confirmation == proof(&d));
    let sent = state(&d).sent;
    let received = state(&d).received;
    assert!(sent >= initial && initial > 524288 && sent - initial < initial / 2 && received < initial / 2);
    writeln!(channel.get_mut(), "{initial} {sent} {received}").unwrap();
}

#[cfg_attr(test, test)]
#[cfg_attr(test, ignore = "isolated native replica with provisioned local control channel")]
pub fn receive_direct() {
    let physical = std::env::var("MD_PEER_BRIDGE").as_deref() == Ok("isolated");
    let ip = if physical {
        // bridge::guest independently validates the executable, session
        // and numeric transport. Never accept a private network interface in CI.
        assert!(cfg!(windows) && std::env::var_os("GITHUB_ACTIONS").is_none());
        let ip = std::env::var("MD_PEER_WIFI").unwrap().parse::<Ipv4Addr>().unwrap();
        assert!(ip.is_private());
        ip
    } else {
        Ipv4Addr::LOCALHOST
    };
    let controller = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    controller.set_nonblocking(true).unwrap();
    let port = controller.local_addr().unwrap().port();
    let (mut cmd, _reverse) = bridge::guest(false, port);
    assert_eq!(physical, _reverse.is_some());
    let mut child = Child(cmd.args([SERVER, "--exact", "--ignored", "--nocapture"])
        .stdin(Stdio::piped()).stdout(Stdio::null()).spawn().unwrap());
    writeln!(child.0.stdin.take().unwrap(), "synthetic-direct-v1 {port} {ip}").unwrap();
    let start = Instant::now();
    let mut channel = loop {
        assert!(child.0.try_wait().unwrap().is_none(), "source exited early");
        assert!(start.elapsed() < Duration::from_secs(15), "control timeout");
        match controller.accept() {
            Ok((s, addr)) if addr.ip().is_loopback() => break control(s),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => thread::sleep(Duration::from_millis(4)),
            _ => panic!("unexpected control transport"),
        }
    };
    drop(controller);
    let invite = line(&mut channel);
    assert!(invite.starts_with(&format!("mdraw-lan-v1|{ip}:")));
    let (proof, reconnect) = join(invite);
    writeln!(channel.get_mut(), "{proof}").unwrap();
    let counts: Vec<u64> = line(&mut channel).split_whitespace().map(|s| s.parse().unwrap()).collect();
    let [initial, sent, received] = counts[..] else { panic!("missing data counters"); };
    assert!(child.0.wait().unwrap().success());
    println!("lan_direct physical={physical} initial={initial} sent={sent} received={received} resume_us={reconnect}");
}
