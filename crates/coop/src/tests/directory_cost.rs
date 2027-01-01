//! Software-only MDC6 exchange. Both revisions use identical project
//! directories, mask data, local input, control frames and encoders.
use super::*;
use std::time::Instant;

fn transmit(message: Message, bytes: &mut usize) -> Message {
    let frames = message.frames(DEFAULT_BUDGET).unwrap();
    let mut decoder = Decoder::new(DEFAULT_BUDGET);
    let mut result = None;
    for frame in frames {
        assert!(result.is_none() && frame.len() <= MAX_FRAME);
        *bytes += frame.len();
        result = decoder.push(&frame).unwrap();
    }
    result.unwrap()
}

fn sync(host: &mut Authority, peer: &mut Replica, bytes: &mut usize) {
    for _ in 0..128 {
        let before = *bytes;
        for message in peer.drain() {
            host.receive(peer.device(), transmit(message, bytes)).unwrap();
        }
        for message in host.drain(peer.device()) {
            peer.receive(transmit(message, bytes)).unwrap();
        }
        if before == *bytes { return; }
    }
    panic!("failed to settle");
}

#[test]
#[ignore = "synthetic directories and off-line edits, no sockets"]
fn peer_directory_cost() {
    let count = std::env::var("MD_PEER_LAYERS").unwrap().parse::<u64>().unwrap();
    let edge = if count == 24 { 4096 } else { 16384 };
    let mut initial = Document::new(edge, edge, Depth::Sixteen).unwrap();
    for id in 2..=count {
        let mut layer = Layer::empty(id, format!("test layer {id}"));
        if id % 16 == 0 {
            layer.pixels.row_mut(16, 17, edge)[0] = [id as u16, 53, 17749, 41111];
        }
        if id == count {
            layer.mask = Some(Default::default());
            layer.mask.as_mut().unwrap().row_mut(11, 10, edge)[0] = [0, 0, 0, 6511];
        }
        initial.layers.push(layer);
    }
    let mut h = host(initial);
    let mut c = Replica::new(9, DEFAULT_BUDGET).unwrap();
    let mut init = 0;
    h.receive(9, transmit(c.connect(), &mut init)).unwrap();
    sync(&mut h, &mut c, &mut init);
    equal(&h, &c);
    let mut wire_bytes = 0;
    let mut local = [0u128; 2];
    let mut recover = 0;
    for sender in [0, 1] {
        h.disconnect(9);
        let mut before = Arc::new(if sender == 0 { h.doc() } else { c.doc().unwrap() }.clone());
        let start = Instant::now();
        for i in 0..12 {
            let mut next = (*before).clone();
            let x = (edge - 256) + i * 8;
            if sender == 0 {
                next.active_mut().pixels.row_mut(x, 200, edge)[0] = [i as u16 + 1, 3, 65417, 39000];
            } else {
                next.active = count;
                next.edit_mask = true;
                let mask = next.active_mut().mask.as_mut().unwrap();
                mask.row_mut(x, 75, edge)[0] = [0, 0, 0, i as u16 + 110];
            }
            let after = Arc::new(next);
            if sender == 0 {
                h.mark_shared(&before, after.clone(), None).unwrap();
            } else {
                c.mark_shared(&before, after.clone(), None).unwrap();
            }
            before = after;
        }
        local[sender] = start.elapsed().as_micros();
        let pending = fingerprint(&before);
        let start = Instant::now();
        h.receive(9, transmit(c.connect(), &mut wire_bytes)).unwrap();
        sync(&mut h, &mut c, &mut wire_bytes);
        recover += start.elapsed().as_micros();
        equal(&h, &c);
        assert_eq!(h.revision(), 12 * (1 + sender as u64));
        assert_eq!(pending, fingerprint(h.doc()));
    }
    let mask = h.doc().layer(count).unwrap().mask.as_ref().unwrap();
    assert_eq!(mask.pixel(11, 10)[3], 6511);
    for i in 0..12 {
        let x = edge - 256 + i * 8;
        assert_eq!(h.doc().layers[0].pixels.pixel(x, 200), [i as u16 + 1, 3, 65417, 39000]);
        assert_eq!(mask.pixel(x, 75)[3], i as u16 + 110);
    }
    assert!(c.doc().unwrap().edit_mask);
    assert_eq!(h.doc().active, 1);
    let digest: String = fingerprint(h.doc()).iter().map(|b| format!("{b:02x}")).collect();
    println!("directory_results {count} {init} {wire_bytes} {digest} {} {} {recover}", local[0], local[1]);
}
