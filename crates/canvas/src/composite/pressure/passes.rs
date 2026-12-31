//! High-overlap rendering with unrelated layer pixels. Keep the reader,
//! transfer functions and all input words identical between the two paths.
use super::*;

std::thread_local! {
    static CONTROL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub(in crate::composite) fn legacy() -> bool { CONTROL.get() }

fn layers(count: usize, kind: &str) -> Document {
    if kind == "adjust" { return fixture(count, true); }
    let mut doc = Document::new(16384, 16384, Depth::Sixteen).unwrap();
    let mut seed = 314159265u32;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as u16
    };
    for i in 0..count {
        if i != 0 { doc.layers.push(Layer::empty(i as u64 + 1, "t")); }
        let l = doc.layers.last_mut().unwrap();
        l.opacity = if i == 0 && kind != "partial" { 65535 } else { 60637 };
        l.blend = match kind {
            "multiply" if i > 0 => Blend::Multiply,
            "masked" | "clip" if i % 3 == 1 => Blend::Multiply,
            _ => Blend::Normal,
        };
        l.clip = kind == "clip" && i % 5 == 2;
        let colors = (0..PIXELS).map(|j| {
            let a = if i == 0 && kind != "partial" { 65535 } else if j % 257 == 1 { 0 } else { next() };
            [next(), next(), next(), a]
        }).collect();
        l.pixels.set(KEY, Some(Arc::new(Tile::from_pixels(colors).unwrap())));
        if matches!(kind, "clip" | "masked") && i % 4 == 1 {
            let mut mask = Tiles::default();
            let alphas = (0..PIXELS).map(|_| [0,0,0,next()]).collect();
            mask.set(KEY, Some(Arc::new(Tile::from_pixels(alphas).unwrap()
                .compact_for_memory().unwrap())));
            l.mask = Some(mask);
            l.mask_density = 54321;
            l.mask_enabled = true;
        }
    }
    doc
}

const KIND: [&str; 6] = ["normal", "partial", "multiply", "masked", "clip", "adjust"];

#[test]
fn verify_page_commands_against_individual_pixels() {
    for kind in KIND {
        let doc = layers(21, kind);
        for paper in [false, true] {
            CONTROL.set(true);
            let expected = flatten_tile(&doc, KEY, paper);
            CONTROL.set(false);
            let actual = flatten_tile(&doc, KEY, paper);
            for (i, (a, e)) in actual.iter().zip(&expected).enumerate() {
                assert_eq!(a, e, "{kind} {i}");
                if i % 521 == 0 {
                    let x = KEY[0] * EDGE + i as u32 % EDGE;
                    let y = KEY[1] * EDGE + i as u32 / EDGE;
                    assert_eq!(*a, sample(&doc, x, y, paper));
                    let n = (tiles::SIDE - i % tiles::SIDE).min(33);
                    let mut row = [CLEAR; 33];
                    sample_span(&doc, x, y, paper, &mut row[..n]);
                    assert_eq!(&row[..n], &expected[i..i+n]);
                }
            }
        }
    }
}

#[test]
#[ignore = "paired render passes in release mode"]
fn paired_render_passes() {
    for count in [24, 48, 128] {
        for kind in KIND {
            let doc = layers(count, kind);
            let mut times = [Vec::new(),Vec::new()];
            let mut reference = None;
            for i in 0..13 {
                for p in [i % 2, 1 - i % 2] {
                    CONTROL.set(p == 0);
                    let t = Instant::now();
                    let actual = flatten_tile(&doc, KEY, false);
                    let elapsed = t.elapsed().as_nanos();
                    CONTROL.set(false);
                    if i >= 2 { times[p].push(elapsed); }
                    if let Some(prev) = &reference {
                        assert!(&actual == prev, "{kind} {i} {p}");
                    } else { reference = Some(actual); }
                }
            }
            let [a,b] = times.map(|mut t| { t.sort_unstable(); t[5] });
            println!("render_pass {count} {kind} {a} {b}");
        }
    }
}
