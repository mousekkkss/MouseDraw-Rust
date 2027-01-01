//! Separate A16 -> byte conversion, page allocation and the real
//! tile-directory handoff. The density is deliberately uncompressible.
use super::*;
use std::{hint::black_box, time::Instant};

fn lines<const N: usize>(src: &[Color], dst: &mut [[u8; 4]]) {
    let (input, tail) = src.as_flattened().as_chunks::<N>();
    let (output, spare) = dst.as_flattened_mut().as_chunks_mut::<N>();
    assert!(tail.is_empty() && spare.is_empty());
    for (out, &samples) in output.iter_mut().zip(input) {
        *out = samples.map(byte);
    }
}

fn blocks<const N: usize>(src: &[Color], dst: &mut Vec<[u8;4]>) {
    let (input, tail) = src.as_flattened().as_chunks::<N>();
    assert!(tail.is_empty());
    for &samples in input {
        let row = samples.map(byte);
        dst.extend_from_slice(row.as_chunks::<4>().0);
    }
}

#[test]
#[ignore="release-only color snapshot measurements"]
fn shared_color_projection() {
    const MODES: usize = 8;
    for n in [4,48,192] {
        let mut plane = Tiles::default();
        let size = [EDGE * n, EDGE];
        for x in 0..n {
            let colors = (0..PIXELS).map(|j| std::array::from_fn(|k| {
                ((x as usize + j * 4 + k) as u16).wrapping_mul(44791)
            })).collect();
            plane.set([x,0],Some(Arc::new(Tile::from_pixels(colors).unwrap())));
        }
        let dirty = plane.iter().map(|(k,_)| k).collect::<BTreeSet<_>>();
        let mut expected = plane.clone();
        assert!(!expected.quantize_eight(size,&dirty));
        // Mode 1 is production including selection and clone-on-write.
        // Modes 2..7 only materialize the projected byte buffers.
        let mut times: [Vec<u128>;MODES] = std::array::from_fn(|_| Vec::new());
        for round in 0..24 {
            for step in 0..MODES {
                let mode = (round+step)%MODES;
                let mut image = plane.clone();
                let mut output = Vec::with_capacity(n as usize);
                let start = Instant::now();
                if mode == 0 {
                    assert!(!image.quantize_eight(size,&dirty));
                } else if mode == 1 {
                    assert!(!image.quantize_compact(size,&dirty));
                } else {
                    for (_, tile) in plane.iter() {
                        let src = black_box(tile.contiguous_pixels().unwrap());
                        let mut data = Vec::with_capacity(PIXELS);
                        match mode {
                            2 => data.extend(src.iter().map(|&p|p.map(byte))),
                            3 => blocks::<16>(src,&mut data),
                            4 => blocks::<32>(src,&mut data),
                            5 => blocks::<64>(src,&mut data),
                            6 => { data.resize(PIXELS,[0;4]); lines::<16>(src,&mut data); }
                            _ => { data.resize(PIXELS,[0;4]); lines::<32>(src,&mut data); }
                        }
                        output.push(data);
                    }
                }
                let ns = start.elapsed().as_nanos();
                if mode <= 1 {
                    assert_eq!(image.len(), expected.len());
                    for (key,tile) in expected.iter() {
                        let current = image.tile(key).unwrap();
                        assert!(current.same_pixels(tile));
                        if mode==1 { assert!(current.buffer_bytes() < BYTES * 2 / 3); }
                    }
                } else {
                    for (tile,(_,raw)) in output.iter().zip(expected.iter()) {
                        assert_eq!(tile.len(), PIXELS);
                        assert!(tile.iter().zip(raw.read_pixels().iter()).all(|(p,q)|
                            p.map(|v| u16::from(v)*257) == *q));
                    }
                }
                if round >= 3 { times[mode].push(ns); }
            }
        }
        for list in &mut times { list.sort_unstable(); }
        let median = times.each_ref().map(|list| list[10]);
        let p95 = times.map(|list| list[19]);
        println!("prefix_bytes {n} {median:?} {p95:?}");
    }
}

#[test]
#[ignore = "release-only private final page measurements"]
fn sole_color_projection() {
    // The final writer is the only owner. Compare conversion, retained
    // bytes and the next edit with the actual release primitive.
    for n in [4, 48, 192, 512] {
        let size = [EDGE * n.min(256), EDGE * u32::div_ceil(n, 256)];
        let mut times = [Vec::new(), Vec::new()];
        let mut retained = [0; 2];
        let mut edit = [Vec::new(), Vec::new()];
        let dirty: BTreeSet<_> = (0..n).map(|i| [i % 256, i / 256]).collect();
        let source = |x: usize, i: usize| {
            let v = (x + i) as u16;
            [!v, v.wrapping_mul(33149), v ^ 2341, v.rotate_left(5)]
        };
        let mut expected = Tiles::default();
        let make = |k: Coord| {
            let values = (0..PIXELS).map(|i| source((k[1]*256+k[0]) as usize,i)).collect();
            Arc::new(Tile::from_pixels(values).unwrap())
        };
        for &k in &dirty { expected.set(k, Some(make(k))); }
        assert!(!expected.quantize_eight(size, &dirty));
        for round in 0..12 {
            for i in [round % 2, 1 - round % 2] {
                let mut image = Tiles::default();
                for &k in &dirty { image.set(k, Some(make(k))); }
                let start = Instant::now();
                if i == 0 {
                    assert!(!image.quantize_eight(size, &dirty));
                } else {
                    assert!(!image.quantize_compact(size, &dirty));
                }
                let ns = start.elapsed().as_nanos();
                retained[i] = image.iter().map(|(_, p)| p.buffer_bytes()).sum::<usize>();
                if i == 1 && n >= 48 {
                    assert_eq!(retained[i], n as usize * (PIXELS * 4 + size_of::<Dense>()));
                }
                for (k, t) in image.iter() {
                    assert!(t.same_pixels(expected.tile(k).unwrap()));
                }
                let pair = image.clone();
                let start = Instant::now();
                for [x,y] in dirty.iter().copied().step_by(8) {
                    image.ink_row(x * EDGE, y * EDGE, size[0], [0; 4]).unwrap()[0] = [1355; 4];
                }
                let change = start.elapsed().as_nanos();
                black_box((&image, pair));
                if round >= 3 { times[i].push(ns); edit[i].push(change); }
            }
        }
        let median = |mut list: Vec<u128>| { list.sort_unstable(); list[4] };
        println!("sole_pages {n} {retained:?} {:?} {:?}", times.map(median), edit.map(median));
    }
}
