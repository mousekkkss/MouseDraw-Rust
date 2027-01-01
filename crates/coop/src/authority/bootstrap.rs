//! Complete handshake over the production frame codec, without a socket.
use super::*;
use mousedraw_canvas::{Depth, EDGE, Layer, PIXELS, Selection, SelectionPage, Tile, Tiles};
use std::io::Cursor;

const HOST: usize = 512 << 20;
const TABLET: usize = 256 << 20;
const SMALL: usize = 8 << 20;
const DEVICE: u64 = 42;

fn relay(message: Message, out: usize, input: usize) -> Result<Message> {
    let mut decoder = Decoder::new(input);
    let mut complete = None;
    for frame in message.frames(out)? {
        assert!(complete.is_none());
        complete = decoder.push(&frame)?;
    }
    complete.ok_or_else(|| INVALID.into())
}

fn hello(host: &mut Authority, guest: &mut Replica, budget: usize) -> Message {
    let request = relay(guest.connect(), budget, host.budget).unwrap();
    host.receive(guest.device(), request).unwrap();
    let mut replies = host.drain(guest.device());
    assert_eq!(replies.len(), 1);
    relay(replies.pop().unwrap(), host.budget, budget).unwrap()
}

fn rejected(doc: Document, budget: usize) {
    let mut h = Authority::new(91, 1, doc, budget).unwrap();
    let mut r = Replica::new(DEVICE, budget).unwrap();
    let reply = hello(&mut h, &mut r, budget);
    assert!(matches!(&reply.body, Body::Unavailable(reason) if reason == LARGE));
    assert!(r.receive(reply).is_err());
    assert!(!r.ready() && h.snapshot.is_none());
    assert_eq!(h.revision(), 0);
}

fn pages(count: u32) -> Document {
    let mut d = Document::new(8192, 8192, Depth::Sixteen).unwrap();
    for n in 0..count {
        let x = n % 64 * EDGE;
        let y = n / 64 * EDGE;
        d.active_mut().pixels.row_mut(x, y, 8192)[0] = [n as u16 + 1, 449, 57061, 0];
    }
    d
}

fn repeated() -> Document {
    let mut d = pages(33);
    for id in 2..=128 {
        let mut layer = Layer::empty(id, "copy");
        layer.pixels = d.current_plane().clone();
        layer.visible = false;
        d.layers.push(layer);
    }
    d
}

#[test]
fn repeated_8k_128_by_33_bootstraps_strictly_with_revision_cover_and_cow() {
    let mut h = Authority::new(91, 1, repeated(), HOST).unwrap();
    let mut after = h.doc().clone();
    after.layers[1].name = "updated".into();
    h.mark_local(after, None).unwrap();
    assert_eq!(h.revision(), 1);
    assert_eq!(h.doc().stored_tiles(), 128 * 33);
    assert_eq!(h.doc().stored_tiles() * mousedraw_canvas::tiles::BYTES, 528 << 20);
    let mut r = Replica::new(DEVICE, TABLET).unwrap();
    let snapshot = hello(&mut h, &mut r, TABLET);
    let Body::Snapshot(at, _, bytes) = &snapshot.body else { panic!("missing snapshot") };
    assert_eq!(*at, h.head);
    assert!(bytes.len() < payload_budget(TABLET));
    let mut reader = mousedraw_mds::Reader::new_with_limit(Cursor::new(bytes.as_ref()), TABLET).unwrap();
    assert_eq!(reader.summary().version.revision, at.revision);
    assert!(reader.summary().required_bytes > HOST);
    assert!(reader.preview().unwrap().starts_with(b"\x89PNG\r\n\x1a\n"));
    drop(reader);
    r.receive(snapshot).unwrap();
    let ack = relay(r.drain().pop().unwrap(), TABLET, HOST).unwrap();
    h.receive(DEVICE, ack).unwrap();
    assert_eq!(h.pending(), 0);
    assert_eq!(r.revision(), 1);
    let received = r.doc().unwrap();
    assert_eq!(delta::digest(h.doc()).unwrap(), delta::digest(received).unwrap());
    let mut edited = received.clone();
    let pixel = [33, 449, 57061, 0];
    assert_eq!(edited.layers[127].pixels.pixel(32 * EDGE, 0), pixel);
    edited.active_mut().pixels.row_mut(32 * EDGE, 0, 8192)[0][1] ^= 1;
    assert_eq!(edited.layers[127].pixels.pixel(32 * EDGE, 0), pixel);
    assert_eq!(received.current_plane().pixel(32 * EDGE, 0), pixel);

    // The current protocol advertises no RAM entitlement. A smaller
    // receiver must still decline even when the compressed message fits.
    let mut tiny = Replica::new(43, SMALL).unwrap();
    let candidate = hello(&mut h, &mut tiny, SMALL);
    assert!(candidate.is_snapshot());
    assert!(tiny.receive(candidate).is_err());
    assert!(!tiny.ready());
    h.disconnect(tiny.device());
    assert_eq!(h.pending(), 0);
}

#[test]
fn independent_8k_128_by_33_solid_pages_cannot_use_the_shared_exception() {
    // Distinct compact solids keep the fixture small. A compressed size or
    // local editor-only admission would incorrectly allow this snapshot.
    let mut d = repeated();
    let mut samples = vec![[0; 4]; PIXELS];
    for (index, layer) in d.layers.iter_mut().enumerate() {
        let mut pixels = Tiles::default();
        for n in 0..33u32 {
            samples.fill([(index * 33 + n as usize + 1) as u16, 7, 391, 0]);
            let page = Tile::compact_samples(&samples, true).unwrap();
            assert!(page.packed_solid().is_some());
            pixels.set([n, 0], Some(Arc::new(page)));
        }
        layer.pixels = pixels;
    }
    assert_eq!(d.stored_tiles(), 128 * 33);
    rejected(d, HOST);
}

#[test]
fn aliases_do_not_discount_logical_assets_selection_or_strict_directory_overhead() {
    let mut assets = pages(1);
    let raw: Arc<[u8]> = vec![0xa5; 1 << 20].into();
    for i in 0..9 {
        assets.assets.insert(format!("example-{i}"), raw.clone());
    }
    rejected(assets, SMALL);

    let mut selected = pages(0);
    let mut mask = Selection::new(selected.dimensions(), 0);
    let a = Arc::new(SelectionPage::new(vec![319; PIXELS]).unwrap());
    for i in 0..257 {
        mask.set_shared_page([i % 64, i / 64], a.clone()).unwrap();
    }
    selected.selection = Some(mask);
    rejected(selected, SMALL);

    // The old quick check just fits. The real strict receiver needs
    // additional room for its directory and temporary decode workspace.
    let exact = pages(64);
    let ctx = Context::standalone();
    let encoded = mousedraw_mds::encode(&exact, 0, &ctx).unwrap();
    assert!(encoded.len() < SMALL);
    assert!(mousedraw_mds::decode_with_limit(&encoded, SMALL, &ctx).is_err());
    rejected(exact, SMALL);
}

#[test]
fn a_real_over_budget_bootstrap_clears_only_after_an_exact_new_acknowledgement() {
    let mut h = Authority::new(91, 1, pages(65), SMALL).unwrap();
    let mut r = Replica::new(DEVICE, SMALL).unwrap();
    let first = hello(&mut h, &mut r, SMALL);
    assert!(matches!(&first.body, Body::Unavailable(reason) if reason == LARGE));
    assert!(r.receive(first).is_err());
    assert!(h.conflict().is_some() && !r.ready());
    h.disconnect(DEVICE);
    let mut smaller = h.doc().clone();
    for n in 56..65 {
        smaller.active_mut().pixels.set([n % 64, n / 64], None);
    }
    h.mark_local(smaller, None).unwrap();
    let next = hello(&mut h, &mut r, SMALL);
    assert!(next.is_snapshot());
    r.receive(next).unwrap();
    assert!(h.conflict().is_some() && r.conflict().is_none());
    let ack = relay(r.drain().pop().unwrap(), SMALL, SMALL).unwrap();
    let mut wrong = ack.clone();
    let Body::Seen(at, _) = &mut wrong.body else { panic!("missing acknowledgement") };
    at.hash[0] ^= 1;
    h.receive(DEVICE, wrong).unwrap();
    assert!(h.conflict().is_some());
    h.receive(DEVICE, ack).unwrap();
    assert!(h.conflict().is_none());
    assert_eq!(h.pending(), 0);
    assert_eq!(h.revision(), 1);
    assert_eq!(delta::digest(h.doc()).unwrap(), delta::digest(r.doc().unwrap()).unwrap());
}

#[test]
fn reconnect_and_exact_ack_cannot_clear_a_real_overlapping_proposal() {
    let mut h = Authority::new(91, 1, pages(1), SMALL).unwrap();
    let mut r = Replica::new(DEVICE, SMALL).unwrap();
    let initial = hello(&mut h, &mut r, SMALL);
    r.receive(initial).unwrap();
    h.receive(DEVICE, r.drain().pop().unwrap()).unwrap();
    let mut mine = r.doc().unwrap().clone();
    mine.active_mut().pixels.row_mut(0, 0, 8192)[0] = [4; 4];
    r.mark_local(mine, None).unwrap();
    let proposal = r.drain().pop().unwrap();
    let mut theirs = h.doc().clone();
    theirs.active_mut().pixels.row_mut(0, 0, 8192)[0] = [5; 4];
    h.mark_local(theirs, None).unwrap();
    h.receive(DEVICE, proposal).unwrap();
    for reply in h.drain(DEVICE) {
        r.receive(reply).unwrap();
    }
    let why = h.conflict().unwrap().to_owned();
    assert!(r.conflict().is_some());
    h.disconnect(DEVICE);
    let reply = hello(&mut h, &mut r, SMALL);
    r.receive(reply).unwrap();
    let ack = r.resend();
    assert!(matches!(&ack.body, Body::Seen(at, _) if *at == h.head));
    h.receive(DEVICE, ack).unwrap();
    assert_eq!(h.conflict(), Some(why.as_str()));
    assert_eq!(r.doc().unwrap().current_plane().pixel(0, 0), [4; 4]);
    assert_eq!(h.doc().current_plane().pixel(0, 0), [5; 4]);
}
