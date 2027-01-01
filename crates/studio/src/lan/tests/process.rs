//! A desktop process and an independent replica. The guest receives a
//! one-session loopback invitation via stdin only. No discovery, gallery,
//! external downloads, logging of invitations or coordinate recording.
use super::*;
use egui::{Rect, pos2, vec2};
use std::{io::Write, process::Stdio};

mod bridge;
pub(crate) mod direct;

const GUEST: &str = "lan::tests::process::replica";
const SIZE: [u32; 2] = [2048, 1536];

fn until(d: &mut Desk, label: &str, mut done: impl FnMut(&mut Desk) -> bool) {
    let start = Instant::now();
    loop {
        d.tick_lan();
        if done(d) { break; }
        if start.elapsed() > Duration::from_secs(40) {
            let s = state(d);
            panic!("{label}: online={}, rev={}, pending={}, conflict={}",
                s.connected, s.stats.revision, s.stats.pending, s.local_conflict);
        }
        thread::sleep(Duration::from_millis(3));
    }
}

fn stable(d: &Desk, revision: u64) -> bool {
    let s = state(d);
    s.connected == 1 && s.stats.revision == revision && s.stats.pending == 0
        && s.handoff.eligible.len() == 1 && !s.local_conflict && s.conflict.is_none()
}

fn send(d: &mut Desk, rev: u64) {
    until(d, "send place", |d| stable(d, rev)
        && d.send_place(state(d).handoff.eligible[0]).is_ok());
}

fn receive(d: &mut Desk, rev: u64) {
    until(d, "receive place", |d| {
        if !stable(d, rev) { return false; }
        let Some(&(peer, place)) = state(d).handoff.offers.first() else { return false };
        if d.accept_place(peer, place).is_err() { return false; }
        assert!(d.lan.command(Cmd::DismissPlace(peer, place)));
        true
    });
}

fn layout(d: &mut Desk, guest: bool) {
    d.view = crate::View::new(SIZE);
    d.view.layout(Rect::from_min_size(pos2(17., 25.),
        if guest { vec2(340., 710.) } else { vec2(970., 680.) }));
}

fn proof(d: &Desk) -> String {
    let doc = d.editor.doc();
    assert_eq!(doc.dimensions(), SIZE);
    assert_eq!(doc.layers.len(), 2);
    assert_eq!(doc.layer(1).unwrap().pixels.pixel(44, 11), RED);
    let second = doc.layer(2).unwrap();
    assert_eq!(second.mask.as_ref().unwrap().pixel(44, 21)[3], 0);
    assert_eq!(second.mask.as_ref().unwrap().pixel(44, 50)[3], u16::MAX);
    assert_eq!(second.pixels.pixel(44, 50), GREEN);
    format!("synchronized {:?}", mousedraw_delta::digest(doc).unwrap())
}

#[cfg_attr(test, test)]
#[cfg_attr(test, ignore = "child of the isolated loopback host")]
pub fn replica() {
    let mut invite = String::new();
    std::io::stdin().read_line(&mut invite).unwrap();
    assert!(invite.starts_with("mdraw-lan-v1|127.0.0.1:"));
    let n = invite.trim_end().len();
    invite.truncate(n);
    let (proof, reconnect) = join(invite);
    println!("{proof}");
    println!("resume_us={reconnect}");
}

fn join(invite: String) -> (String, u128) {
    let mut d = scene(true);
    d.lan.pairing(Some(invite));
    d.start_lan(false).unwrap();
    until(&mut d, "guest ready", |d| d.lan.key().is_some()
        && d.editor.doc().dimensions() == SIZE && state(d).connected == 1);
    layout(&mut d, true);
    let key = d.projects.current.key;
    d.brush_mut().size = 47.;
    d.color = [79, 201, 65];
    receive(&mut d, 1);
    assert_eq!(d.brush().size, 47.);
    assert_eq!(d.color, [79, 201, 65]);
    assert_eq!(d.editor.doc().layer(1).unwrap().pixels.pixel(44, 11), RED);
    assert!(d.view.mirror && !d.view.fitted);
    assert_eq!(d.view.radians, -0.75);
    assert!((d.view.zoom - 7.5).abs() < 0.001);
    assert_eq!(d.editor.doc().active, 2);
    assert!(d.editor.doc().edit_mask);
    assert!(d.lan.command(Cmd::Break));
    until(&mut d, "disconnect", |d| state(d).connected == 0);
    let offline = Instant::now();
    ink_with_tool(&mut d, Tool::Eraser, 21., RED);
    until(&mut d, "offline mask replay", |d| stable(d, 2));
    assert_eq!(d.projects.current.key, key);
    assert!(d.editor.edit_mask(false));
    d.view.fit();
    send(&mut d, 2);
    let reconnect = offline.elapsed().as_micros();
    until(&mut d, "final stroke", |d| stable(d, 3)
        && d.editor.doc().layer(2).unwrap().pixels.pixel(44, 50) == GREEN);
    assert_eq!(d.projects.current.key, key);
    assert_eq!(d.brush().size, 47.);
    assert_eq!(d.color, [79, 201, 65]);
    (proof(&d), reconnect)
}

struct Child(std::process::Child);
impl Drop for Child {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[cfg_attr(test, test)]
#[cfg_attr(test, ignore = "separate native processes, optionally through hosted Android reverse transport")]
pub fn separate_host() {
    let avd = std::env::var("MD_CI_AVD_PAIR").as_deref() == Ok("1");
    let mut d = source(IpAddr::from([127, 0, 0, 1]));
    let endpoint = d.lan.invitation.split('|').nth(1).unwrap()
        .parse::<std::net::SocketAddr>().unwrap();
    assert!(endpoint.ip().is_loopback());
    let (mut cmd, _tunnel) = bridge::guest(avd, endpoint.port());
    let mut child = Child(cmd.args([GUEST, "--exact", "--ignored", "--nocapture"])
        .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap());
    writeln!(child.0.stdin.take().unwrap(), "{}", d.lan.invitation.as_str()).unwrap();
    let initial = play(&mut d, || child.0.try_wait().unwrap().is_some());
    until(&mut d, "guest proof", |_| child.0.try_wait().unwrap().is_some());
    assert!(child.0.wait().unwrap().success());
    let mut output = String::new();
    std::io::Read::read_to_string(&mut child.0.stdout.take().unwrap(), &mut output).unwrap();
    assert!(output.contains(&proof(&d)));
    let reconnect = output.lines().find_map(|l| l.strip_prefix("resume_us="))
        .and_then(|v| v.parse::<u64>().ok()).expect("missing guest timing");
    let sent = state(&d).sent;
    let received = state(&d).received;
    // Offline work must not trigger another full seed in either direction.
    assert!(initial >= 512 * 1024 && sent - initial < initial / 2 && received < initial / 2);
    println!("lan_process avd={avd} initial={initial} sent={sent} received={received} resume_us={reconnect}");
}

fn source(route: IpAddr) -> Desk {
    let mut d = scene(false);
    d.editor = Editor::new(Document::new(SIZE[0], SIZE[1], Depth::Sixteen).unwrap());
    d.editor.edit("fixture", |doc| {
        // More than 1 MiB of non-uniform, unrelated source pages. A later
        // change must not require another complete initial transfer.
        let mut value = 23417u32;
        for y in 256..512 {
            let mut x = 0;
            while x < 512 {
                let row = doc.active_mut().pixels.row_mut(x, y, SIZE[0]);
                for p in &mut *row {
                    value = value.wrapping_mul(1664525).wrapping_add(1013904223);
                    *p = [value as u16, (value >> 16) as u16, y as u16, 65123];
                }
                x += row.len() as u32;
            }
        }
        Ok(())
    }).unwrap();
    d.editor.add_layer().unwrap();
    d.editor.add_mask(true).unwrap();
    d.editor.activate(1);
    d.lan.route = Some(route);
    d.start_lan(true).unwrap();
    until(&mut d, "invite", |d| !d.lan.invitation.is_empty());
    d
}

fn play(d: &mut Desk, mut gone: impl FnMut() -> bool) -> u64 {
    until(d, "host ready", |d| {
        assert!(!gone(), "guest exited before joining");
        stable(d, 0)
    });
    layout(d, false);
    d.brush_mut().size = 31.;
    d.color = [131, 191, 173];
    let initial = state(d).sent;
    ink(d, 11., RED);
    assert!(d.editor.activate(2) && d.editor.edit_mask(true));
    d.view.fitted = false;
    d.view.mirror = true;
    d.view.radians = -0.75;
    d.view.zoom = 15.;
    d.view.pan = vec2(17., -36.);
    send(d, 1);
    receive(d, 2);
    assert!(d.view.fitted && d.view.mirror && !d.editor.doc().edit_mask);
    assert_eq!(d.view.radians, 0.);
    assert_eq!(d.brush().size, 31.);
    assert_eq!(d.color, [131, 191, 173]);
    assert_eq!(d.editor.doc().active, 2);
    assert_eq!(d.editor.doc().layer(2).unwrap().mask.as_ref().unwrap().pixel(44, 21)[3], 0);
    ink(d, 50., GREEN);
    initial
}
