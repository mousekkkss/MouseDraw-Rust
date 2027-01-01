//! An editor can legitimately outgrow its full-transfer budget by applying
//! small increments. A failed forced copy must not strand a verified pair.
use super::*;
use mousedraw_canvas::{Depth, EDGE};

const CAP: usize = 8 << 20;
const TABLET: Device = 42;
const WIDTH: u32 = 2048;

fn wire(message: Message) -> Message {
    Message::decode(&message.encode(CAP).unwrap(), CAP).unwrap()
}

fn reply(h: &mut Authority) -> Message {
    let mut out = h.drain(TABLET);
    assert_eq!(out.len(), 1);
    wire(out.pop().unwrap())
}

fn acknowledge(h: &mut Authority, r: &mut Replica) {
    // Neither automatic upload nor a timed resend is enabled in manual mode.
    let mut messages = r.drain_control();
    assert_eq!(messages.len(), 1, "expected one verified control acknowledgement");
    let ack = wire(messages.pop().unwrap());
    assert!(matches!(&ack.body, Body::Seen(at, false) if *at == h.head));
    h.receive(TABLET, ack).unwrap();
    assert!(h.drain_control(TABLET).is_empty());
    assert!(h.drain(TABLET).is_empty());
    assert!(r.drain_control().is_empty());
}

fn pages(doc: &mut Document, range: std::ops::Range<u32>) {
    for i in range {
        let x = (i % 16) * EDGE;
        let y = (i / 16) * EDGE;
        doc.active_mut().pixels.row_mut(x, y, WIDTH)[0] = [i as u16 + 1, 5, 259, 0];
    }
}

fn paired() -> (Authority, Replica) {
    let mut doc = Document::new(WIDTH, 1024, Depth::Sixteen).unwrap();
    pages(&mut doc, 0..56);
    let mut h = Authority::new(91, 1, doc, CAP).unwrap();
    let mut r = Replica::new(TABLET, CAP).unwrap();
    h.receive(TABLET, wire(r.connect())).unwrap();
    let first = reply(&mut h);
    assert!(first.is_snapshot());
    r.receive(first).unwrap();
    acknowledge(&mut h, &mut r);

    let mut expanded = h.doc().clone();
    pages(&mut expanded, 56..65);
    assert!(expanded.stored_tiles() * mousedraw_canvas::tiles::BYTES > CAP);
    h.mark_local(expanded, None).unwrap();
    let update = reply(&mut h);
    assert!(matches!(&update.body, Body::Updates(_)));
    r.receive(update).unwrap();
    acknowledge(&mut h, &mut r);
    assert_eq!(h.acknowledged(TABLET), Some(1));
    assert_eq!(delta::digest(h.doc()).unwrap(), delta::digest(r.doc().unwrap()).unwrap());
    (h, r)
}

fn failed_repair_and_rejoin(h: &mut Authority, r: &mut Replica) -> Message {
    h.repair(TABLET).unwrap();
    let failed = reply(h);
    assert!(matches!(&failed.body, Body::Unavailable(reason) if reason == LARGE));
    assert!(r.receive(failed).is_err());
    assert!(h.conflict().is_some() && r.ready());
    assert_eq!(r.has_local_conflict(), r.conflict() != Some(LARGE));
    h.disconnect(TABLET);
    h.receive(TABLET, wire(r.connect())).unwrap();
    let same = reply(h);
    assert!(matches!(&same.body, Body::Receipt(at, _) if *at == h.head));
    r.receive(same.clone()).unwrap();
    // Sending a receipt is not proof the tablet actually got it.
    assert!(h.conflict().is_some());
    same
}

#[test]
fn manual_reconnect_after_refused_full_copy_confirms_the_existing_head_once() {
    let (mut h, mut r) = paired();
    let same = failed_repair_and_rejoin(&mut h, &mut r);
    assert_eq!((h.pending(), r.pending()), (0, 0));
    assert_eq!(h.revision(), r.revision());
    acknowledge(&mut h, &mut r);
    assert!(h.conflict().is_none() && r.conflict().is_none());
    for _ in 0..2 {
        r.receive(same.clone()).unwrap();
        assert!(r.drain_control().is_empty() && r.drain().is_empty());
        assert!(h.drain(TABLET).is_empty());
    }
}

#[test]
fn failed_repair_keeps_the_unreported_stroke_available_for_explicit_sync() {
    let (mut h, mut r) = paired();
    let mut local = r.doc().unwrap().clone();
    local.active_mut().pixels.row_mut(11, 9, WIDTH)[0] = [3, 71, 603, 47653];
    let expected = delta::digest(&local).unwrap();
    r.mark_local(local, None).unwrap();
    let _ = failed_repair_and_rejoin(&mut h, &mut r);
    assert!(r.conflict().is_none(), "a delivery failure blocked an unrelated edit");
    acknowledge(&mut h, &mut r);
    assert!(h.conflict().is_none());
    assert_eq!(r.pending(), 1);
    assert_eq!(delta::digest(r.doc().unwrap()).unwrap(), expected);
    assert_eq!(h.doc().current_plane().pixel(11, 9), [0; 4]);
    let offer = r.drain().pop().expect("manual sync should release the held stroke");
    assert!(matches!(&offer.body, Body::Offer(..)));
    h.receive(TABLET, wire(offer)).unwrap();
    r.receive(reply(&mut h)).unwrap();
    acknowledge(&mut h, &mut r);
    assert_eq!((h.revision(), r.revision()), (2, 2));
    assert_eq!((h.pending(), r.pending()), (0, 0));
    assert_eq!(delta::digest(h.doc()).unwrap(), expected);
    assert_eq!(delta::digest(r.doc().unwrap()).unwrap(), expected);
}

#[test]
fn an_overlapping_rejection_survives_the_failed_full_copy_and_exact_receipt() {
    let (mut h, mut r) = paired();
    let mut mine = r.doc().unwrap().clone();
    mine.active_mut().pixels.row_mut(11, 9, WIDTH)[0] = [7; 4];
    r.mark_local(mine, None).unwrap();
    let offer = r.drain().pop().unwrap();
    let mut theirs = h.doc().clone();
    theirs.active_mut().pixels.row_mut(11, 9, WIDTH)[0] = [8; 4];
    h.mark_local(theirs, None).unwrap();
    h.receive(TABLET, wire(offer)).unwrap();
    for message in h.drain(TABLET) {
        r.receive(wire(message)).unwrap();
    }
    let reason = r.conflict().unwrap().to_owned();
    assert!(r.has_local_conflict());
    assert_ne!(reason, LARGE);
    assert_eq!(h.conflict(), Some(reason.as_str()));
    let _ = failed_repair_and_rejoin(&mut h, &mut r);
    acknowledge(&mut h, &mut r);
    assert_eq!(h.conflict(), Some(reason.as_str()));
    assert_eq!(r.conflict(), Some(reason.as_str()));
    assert!(r.drain().is_empty());
    assert_eq!(r.pending(), 1);
    assert_eq!(h.doc().current_plane().pixel(11, 9), [8; 4]);
    assert_eq!(r.doc().unwrap().current_plane().pixel(11, 9), [7; 4]);
}

struct OfflineChoice {
    h: Authority,
    r: Replica,
    previous: Checkpoint,
    old_ticket: u64,
    original: Document,
    retire: Message,
}

// Keep a genuine conflicting edit while a separate repair delivery fails.
// The user can save the old branch and accept the last confirmed PC picture
// before the next connection has even been established.
fn choose_while_offline() -> OfflineChoice {
    let (mut h, mut r) = paired();
    let previous = h.head;
    let mut mine = r.doc().unwrap().clone();
    mine.active_mut().pixels.row_mut(11, 9, WIDTH)[0] = [7; 4];
    let expected = delta::digest(&mine).unwrap();
    r.mark_local(mine, None).unwrap();
    let offer = r.drain().pop().unwrap();
    let old_ticket = offer.ticket;
    let mut theirs = h.doc().clone();
    theirs.active_mut().pixels.row_mut(11, 9, WIDTH)[0] = [8; 4];
    h.mark_local(theirs, None).unwrap();
    h.receive(TABLET, wire(offer)).unwrap();
    for message in h.drain(TABLET) {
        r.receive(wire(message)).unwrap();
    }
    let rejected = r.conflict().unwrap().to_owned();
    assert_ne!(rejected, LARGE);
    assert_eq!(r.revision(), h.revision());
    h.repair(TABLET).unwrap();
    let failed = reply(&mut h);
    assert!(matches!(&failed.body, Body::Unavailable(why) if why == LARGE));
    assert!(r.receive(failed).is_err());
    h.disconnect(TABLET);
    assert_eq!(r.conflict(), Some(rejected.as_str()));
    let original = r.accept_authority().unwrap();
    assert_eq!(delta::digest(&original).unwrap(), expected);
    assert_eq!(delta::digest(r.doc().unwrap()).unwrap(), h.head.hash);
    assert_eq!(r.pending(), 1);
    assert!(r.drain_control().is_empty());

    h.receive(TABLET, wire(r.connect())).unwrap();
    let opening = reply(&mut h);
    assert_ne!(opening.ticket, old_ticket);
    assert!(matches!(&opening.body, Body::Receipt(at, 0) if *at == h.head));
    r.receive(opening).unwrap();
    assert_eq!(h.conflict(), Some(rejected.as_str()));
    let mut outgoing = r.drain_control();
    assert_eq!(outgoing.len(), 1);
    let retire = wire(outgoing.pop().unwrap());
    assert!(matches!(&retire.body, Body::Retire(at, 1) if *at == h.head));
    OfflineChoice { h, r, previous, old_ticket, original, retire }
}

#[test]
fn resolving_offline_confirms_the_exact_rejoin_head_even_when_retire_goes_first() {
    let OfflineChoice { mut h, mut r, original, retire, .. } = choose_while_offline();
    let head = h.head;
    h.receive(TABLET, retire.clone()).unwrap();
    let confirmed = reply(&mut h);
    assert!(matches!(&confirmed.body, Body::Receipt(at, 1) if *at == head));
    r.receive(confirmed.clone()).unwrap();
    // A manual link must settle with only control traffic. A lost delivery
    // warning cannot require a new stroke, a timed retry or a forced sync.
    for ack in r.drain_control() {
        assert!(matches!(&ack.body, Body::Seen(at, false) if *at == head));
        h.receive(TABLET, wire(ack)).unwrap();
    }
    assert_eq!((h.pending(), r.pending()), (0, 0));
    assert!(h.conflict().is_none(), "stale delivery warning after exact retirement");
    assert!(r.conflict().is_none());
    for _ in 0..2 {
        r.receive(confirmed.clone()).unwrap();
        assert!(r.drain_control().is_empty());
        h.receive(TABLET, retire.clone()).unwrap();
        for response in h.drain_control(TABLET) {
            assert!(matches!(&response.body, Body::Receipt(at, 1) if *at == head));
            r.receive(wire(response)).unwrap();
        }
        assert!(r.drain_control().is_empty() && h.drain(TABLET).is_empty());
        assert!(r.drain().is_empty());
        assert!(h.conflict().is_none() && r.conflict().is_none());
    }
    assert_eq!(original.current_plane().pixel(11, 9), [7; 4]);
    assert_eq!(h.doc().current_plane().pixel(11, 9), [8; 4]);
    assert_eq!(delta::digest(r.doc().unwrap()).unwrap(), head.hash);
    assert_eq!(h.revision(), head.revision);
}

#[test]
fn only_the_current_ticket_and_verified_head_can_clear_a_failed_delivery() {
    let OfflineChoice { mut h, mut r, previous, old_ticket, retire, .. } = choose_while_offline();
    let head = h.head;
    let mut late = retire.clone();
    late.ticket = old_ticket;
    let rejected = h.conflict().unwrap().to_owned();
    assert!(h.receive(TABLET, wire(late)).is_err());
    assert_eq!(h.conflict(), Some(rejected.as_str()));
    assert_eq!(h.peers[&TABLET].through, 0);
    assert!(h.drain_control(TABLET).is_empty());

    // A valid retirement resolves its own conflict. Neither an earlier
    // revision nor a same-number, different image verifies this delivery.
    let mut other = head;
    other.hash[0] ^= 1;
    for at in [previous, other] {
        let mut stale = retire.clone();
        stale.body = Body::Retire(at, 1);
        h.receive(TABLET, wire(stale)).unwrap();
        assert_eq!(h.conflict(), Some(LARGE));
    }
    let mut old_receipt = Message {
        device: h.host,
        project: h.project,
        ticket: old_ticket,
        body: Body::Receipt(head, 1),
    };
    r.receive(wire(old_receipt.clone())).unwrap();
    assert_eq!(r.pending(), 1);
    old_receipt.ticket = retire.ticket;
    old_receipt.body = Body::Receipt(previous, 1);
    r.receive(wire(old_receipt)).unwrap();
    assert_eq!(r.pending(), 1);
    assert!(r.drain_control().is_empty());
    assert_eq!(h.conflict(), Some(LARGE));
    assert_eq!(delta::digest(r.doc().unwrap()).unwrap(), head.hash);
}

#[test]
fn a_bare_receipt_cannot_consume_an_unreported_edit() {
    let (mut h, mut r) = paired();
    let mut local = r.doc().unwrap().clone();
    local.active_mut().pixels.row_mut(59, 91, WIDTH)[0] = [1, 3, 7, 32767];
    let expected = delta::digest(&local).unwrap();
    r.mark_local(local, None).unwrap();
    h.disconnect(TABLET);
    h.receive(TABLET, wire(r.connect())).unwrap();
    let same = reply(&mut h);
    let mut malformed = same.clone();
    malformed.body = Body::Receipt(h.head, 1);
    assert!(r.receive(wire(malformed)).is_err());
    assert_eq!(r.pending(), 1);
    assert_eq!(delta::digest(r.doc().unwrap()).unwrap(), expected);
    assert!(r.drain_control().is_empty());
    r.receive(same).unwrap();
    acknowledge(&mut h, &mut r);
    assert_eq!(r.pending(), 1);
    h.receive(TABLET, wire(r.drain().pop().unwrap())).unwrap();
    r.receive(reply(&mut h)).unwrap();
    acknowledge(&mut h, &mut r);
    assert_eq!((h.pending(), r.pending()), (0, 0));
    assert_eq!(delta::digest(r.doc().unwrap()).unwrap(), expected);
    assert_eq!(delta::digest(h.doc()).unwrap(), expected);
}
