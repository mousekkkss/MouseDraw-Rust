//! Matched 16K regions. Storage changes, layer content does not.
use super::*;
use crate::{Depth, Tile, Tiles};
use std::{sync::Arc, time::Instant};

const KEY: Coord = [65, 59];

std::thread_local! {
    static INDIVIDUAL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub(super) fn individual_reads() -> bool { INDIVIDUAL.get() }

fn fixture(count: usize, compact: bool) -> Document {
    let mut d = Document::new(16384, 16384, Depth::Sixteen).unwrap();
    let page = |data| {
        let tile = Tile::from_pixels(data).unwrap();
        Arc::new(if compact { tile.compact_for_memory().unwrap() } else { tile })
    };
    for i in 0..count {
        if i > 0 { d.layers.push(Layer::empty(i as u64 + 1, "x")); }
        let layer = d.layers.last_mut().unwrap();
        layer.opacity = 44879;
        layer.clip = i % 4 == 1;
        let mut seed = 67u32 + i as u32;
        let mut next = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 16) as u16
        };
        if i % 19 == 18 {
            let a = mousedraw_tone::Adjustment::new(83, [0; 3], [255; 3]).unwrap();
            crate::effect::set_adjustment(layer, &a).unwrap();
        } else {
            if i % 11 == 7 { layer.blend = Blend::Multiply; }
            let colors = (0..PIXELS).map(|_| {
                let mut channel = || (next() >> 8) * 257;
                [channel(), channel(), channel(), channel()]
            }).collect();
            layer.pixels.set(KEY, Some(page(colors)));
        }
        let mut mask = Tiles::default();
        let alphas = (0..PIXELS).map(|_| [0, 0, 0, next()]).collect();
        mask.set(KEY, Some(page(alphas)));
        layer.mask = Some(mask);
        layer.mask_density = 51313;
        layer.mask_enabled = true;
    }
    d
}

fn resident(doc: &Document) -> usize {
    doc.layers.iter().map(|l| {
        l.pixels.tile(KEY).map_or(0, |p| p.buffer_bytes())
            + l.mask.as_ref().unwrap().tile(KEY).unwrap().buffer_bytes()
    }).sum()
}

#[test]
fn cold_masks_match_raw_layers_without_promoting_for_readers() {
    let raw = fixture(24, false);
    let doc = fixture(24, true);
    let bytes = resident(&doc);
    assert!(bytes < resident(&raw) / 2);
    for paper in [false, true] {
        let expected = flatten_tile(&raw, KEY, paper);
        assert_eq!(flatten_tile(&doc, KEY, paper), expected);
        for i in (0..PIXELS).step_by(359) {
            let x = KEY[0] * EDGE + i as u32 % EDGE;
            let y = KEY[1] * EDGE + i as u32 / EDGE;
            assert_eq!(sample(&doc, x, y, paper), expected[i]);
            let n = (tiles::SIDE - i % tiles::SIDE).min(37);
            let mut row = vec![CLEAR; n];
            sample_span(&doc, x, y, paper, &mut row);
            assert_eq!(row, &expected[i..i + n]);
        }
    }
    assert_eq!(resident(&doc), bytes);
}

#[test]
#[ignore = "release masked tile pressure"]
fn paired_masked_regions() {
    for count in [24, 48, 128] {
        let docs = [fixture(count, false), fixture(count, true)];
        let expected = flatten_tile(&docs[0], KEY, false);
        let before = docs.each_ref().map(resident);
        let mut samples = [Vec::new(), Vec::new(), Vec::new()];
        for i in 0..13 {
            for j in [i % 3, (i + 1) % 3, (i + 2) % 3] {
                // Use the same cold pages to isolate mask read granularity.
                INDIVIDUAL.set(j == 2);
                let start = Instant::now();
                let colors = flatten_tile(&docs[j.min(1)], KEY, false);
                let elapsed = start.elapsed().as_nanos();
                INDIVIDUAL.set(false);
                assert_eq!(colors, expected);
                if i >= 2 { samples[j].push(elapsed); }
            }
        }
        assert_eq!(docs.each_ref().map(resident), before);
        let elapsed = samples.map(|mut seq| { seq.sort_unstable(); seq[5] });
        println!("masked_region layers={count} resident={before:?} raw_p50_ns={} compact_p50_ns={} per_pixel_p50_ns={}", elapsed[0], elapsed[1], elapsed[2]);
    }
}

#[test]
fn row_plans_match_full_stack_through_gaps_and_clipping_chains() {
    let mut d = Document::new(13 * EDGE + 1, EDGE + 1, Depth::Sixteen).unwrap();
    let mut seed = 3201_u32;
    for i in 0..64 {
        if i > 0 { d.layers.push(Layer::empty(i + 1, "x")); }
        let l = d.layers.last_mut().unwrap();
        l.clip = matches!(i % 7, 0 | 2 | 3 | 4);
        l.visible = i % 8 != 1;
        l.opacity = if i % 17 == 1 { 0 } else { 54239 };
        if i % 13 == 4 {
            let p = mousedraw_tone::Adjustment::new(83, [0; 3], [255; 3]).unwrap();
            crate::effect::set_adjustment(l, &p).unwrap();
            continue;
        }
        if i % 9 == 3 { l.blend = Blend::Multiply; }
        if i % 3 == 1 {
            l.mask = Some(Tiles::default());
            l.mask_enabled = true;
            l.mask_default = (i * 53) as u16;
        }
        for j in 0..5 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let x = seed % 14 * EDGE;
            let y = if j == 2 { EDGE } else { 0 };
            let v = seed as u16;
            l.pixels.row_mut(x, y, d.width).fill([v, !v, v.rotate_left(1), v]);
        }
    }
    let mut reader = CompositeRows::new(&d);
    for paper in [true, false] {
        for y in [EDGE, 0, 1, EDGE + 1, 0] {
            for x in [0, EDGE - 3, 2 * EDGE + 1, 13 * EDGE] {
                let mut want = vec![CLEAR; d.width as usize + 2];
                let mut got = vec![[49; 4]; want.len()];
                sample_span(&d, x, y, paper, &mut want);
                reader.sample(x, y, paper, &mut got);
                assert_eq!(got, want);
            }
        }
    }
}

mod passes;
pub(super) use passes::legacy;

mod tone;
