//! Synthetic 16-bit updates. Time the real size checks with the same owned
//! edit and the same layer directory used to construct the proposal.
use super::*;
use crate::operation::{Commit, Proposal};
use std::hint::black_box;
use std::time::Instant;

fn edits(pages: u32) -> (Document, Document) {
    let mut initial = Document::new(8192, 8192, Depth::Sixteen).unwrap();
    for id in 2..=128 {
        initial.layers.push(Layer::empty(id, format!("layer {id}")));
    }
    let mut after = initial.clone();
    let mut word = 1_682_773_801u32;
    for page in 0..pages {
        for row in 0..128 {
            let x = (page & 15) * 128;
            let y = (page >> 4) * 128 + row;
            for pixel in after.active_mut().pixels.row_mut(x, y, 8192) {
                for channel in pixel {
                    word ^= word << 13;
                    word ^= word >> 17;
                    word ^= word << 5;
                    *channel = word as u16;
                }
            }
        }
    }
    (initial, after)
}

fn proposal(initial: &Document, after: &Document) -> Commit {
    let p = Proposal::prepare(9, 129, initial, after, None, DEFAULT_BUDGET).unwrap().unwrap();
    assert!(p.valid());
    Commit { revision: 16_385, proposal: Arc::new(p) }
}

fn counts(entry: &Commit) -> [usize; 3] {
    let Action::Tiles(patch) = &entry.proposal.action else { panic!("missing tiles") };
    [size(patch).unwrap(), size(&entry.proposal).unwrap(), size(entry).unwrap()]
}

#[test]
fn actual_edits_agree_with_the_wire_at_each_limit() {
    let (initial, after) = edits(1);
    let entry = proposal(&initial, &after);
    let Action::Tiles(patch) = &entry.proposal.action else { unreachable!() };
    let bytes = |v: Vec<u8>| v.len();
    let sizes = [
        bytes(postcard::to_allocvec(patch).unwrap()),
        bytes(postcard::to_allocvec(&entry.proposal).unwrap()),
        bytes(postcard::to_allocvec(&entry).unwrap()),
    ];
    assert_eq!(counts(&entry), sizes);
    let summary = delta::summary(&after, DEFAULT_BUDGET).unwrap();
    assert_eq!(size(&summary).unwrap(), postcard::to_allocvec(&summary).unwrap().len());
    let msg = Message {
        device: 3,
        project: 9,
        ticket: 77,
        body: Body::Updates(vec![Arc::new(entry)]),
    };
    let limit = postcard::to_allocvec(&msg).unwrap().len();
    assert_eq!(size(&msg).unwrap(), limit);
    assert!(msg.frames(limit - 1).is_err());
    assert!(msg.frames(limit).is_ok());
}

#[cfg(target_os = "linux")]
fn high_water_kib() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let line = status.lines().find(|v| v.starts_with("VmHWM:")).unwrap();
    line.split_whitespace().nth(1).unwrap().parse().unwrap()
}

#[test]
#[cfg(target_os = "linux")]
#[ignore = "measure before and after in independent capped processes"]
fn count_live_tiles() {
    let n = std::env::var("MD_SIZE_PAGES").unwrap().parse::<u32>().unwrap();
    assert!(matches!(n, 8 | 64 | 192 | 384));
    let (initial, after) = edits(n);
    let start = Instant::now();
    let entry = proposal(&initial, &after);
    let prepare_us = start.elapsed().as_micros();
    let expected = counts(&entry);
    assert!(expected[0] >= n as usize * 128 * 128 * 8);
    let mut samples = [0u128; 7];
    for ns in &mut samples {
        let start = Instant::now();
        let sizes = counts(black_box(&entry));
        *ns = start.elapsed().as_nanos();
        assert_eq!(black_box(sizes), expected);
    }
    let peak = high_water_kib();
    samples.sort_unstable();
    let target = delta::digest(&after).unwrap();
    drop(after);
    let applied = entry.proposal.apply(&initial, true, DEFAULT_BUDGET).unwrap();
    assert_eq!(target, delta::digest(&applied).unwrap());
    println!("measure_tiles {n} {} {} {} {} {} {} {} {}",
             expected[0], expected[1], expected[2],
             target.iter().map(|v| format!("{v:02x}")).collect::<String>(),
             prepare_us, samples[3], samples[6], peak);
}
