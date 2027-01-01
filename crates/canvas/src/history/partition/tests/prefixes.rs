//! Retain three confirmed prefixes plus the release, as a delayed display
//! can do. The byte counter de-duplicates pages, and excludes the oracle.
//! Timings exclude pixel comparisons and the post-stroke history checks.
use super::*;

mod trains;
mod tint;
use std::{
    collections::HashSet,
    hash::{DefaultHasher, Hash, Hasher},
    sync::Arc,
    time::Instant,
};

fn specimen(size: u32, kind: &str) -> StrokeSpec {
    let mut spec = wide();
    let b = &mut spec.brush;
    b.size = size as f32;
    b.minimum_size = 0.7;
    b.hardness = 0.58;
    b.spacing = 0.14;
    if kind != "rgb" {
        b.tip = None;
    }
    if kind == "grain" || kind == "paper" {
        b.texture = Texture::new(67, 59, (0..67 * 59)
            .map(|i| (i as u16).wrapping_mul(35023)).collect());
        b.texture_strength = 0.87;
        b.texture_angle = 0.31;
        b.texture_scale = 0.78;
    }
    if kind == "paper" {
        b.paper = Some(mousedraw_ink::Paper { depth: 0.76, stretch: 1.2 });
        b.tip = Texture::new(35, 37, (0..35 * 37)
            .map(|i| (i as u16).wrapping_mul(14213)).collect());
    }
    spec
}

fn hash(tiles: &Tiles) -> u64 {
    let mut h = DefaultHasher::new();
    for (key, page) in tiles.iter() {
        key.hash(&mut h);
        page.read_pixels().as_ref().hash(&mut h);
    }
    h.finish()
}

fn bytes(frames: &[Tiles]) -> usize {
    let mut seen = HashSet::new();
    frames.iter().flat_map(Tiles::iter)
        .filter(|(_, tile)| seen.insert(Arc::as_ptr(tile)))
        .map(|(_, tile)| tile.buffer_bytes()).sum()
}

fn packets(mut ed: Editor, spec: StrokeSpec, compact: bool) -> (Vec<Tiles>, [u128; 4]) {
    let path: [InkPoint; 24] = std::array::from_fn(|i| {
        let x = if i < 12 { i } else { 23 - i };
        InkPoint::new(221. + 147.7 * x as f32, 347. + i as f32 * 32.8,
            0.48 + (i * 37 % 13) as f32 * 0.041, i as u64 * 4167)
    });
    let mut dabs = Vec::new();
    let mut frames = Vec::with_capacity(4);
    let mut times = [0; 4];
    assert!(ed.begin(spec));
    if compact { ed.pack_on_release(); }
    for (i, points) in path.chunks_exact(8).enumerate() {
        let start = Instant::now();
        if !ed.try_push_batch_into(points, &mut dabs) {
            for &point in points { ed.push_into(point, &mut dabs); }
        }
        times[i] = start.elapsed().as_micros();
        frames.push(ed.doc().current_plane().clone());
    }
    let start = Instant::now();
    assert!(ed.end_at(InkPoint::new(103.6, 1261.7, 0., 24 * 4167)));
    times[3] = start.elapsed().as_micros();
    frames.push(ed.doc().current_plane().clone());
    assert!(ed.undo() && ed.doc().current_plane().is_empty());
    assert!(ed.redo());
    assert_eq!(hash(ed.doc().current_plane()), hash(&frames[3]));
    (frames, times)
}

#[test]
#[ignore = "release comparison with three live display snapshots"]
fn live_prefix_cost() {
    for bits in [8, 16] {
        let depth = if bits == 8 { Depth::Eight } else { Depth::Sixteen };
        for size in [256, 512, 1024, 2048, 4096] {
            for kind in ["round", "grain", "paper", "rgb"] {
                let doc = Document::new(2048, 1536, depth).unwrap();
                let spec = specimen(size, kind);
                let (frames, times) = packets(Editor::new(doc.clone()), spec.clone(), true);
                let peak = bytes(&frames);
                let end = bytes(&frames[3..]);
                let (raw, _) = packets(Editor::new(doc), spec, false);
                let mut signature = DefaultHasher::new();
                for (frame, expected) in frames.iter().zip(&raw) {
                    assert_eq!(frame.len(), expected.len());
                    for (key, page) in frame.iter() {
                        assert!(expected.tile(key).is_some_and(|other| page.same_pixels(other)),
                            "{bits} {size} {kind} {key:?}");
                    }
                    hash(frame).hash(&mut signature);
                }
                assert_eq!(bytes(&frames), peak);
                let digest = signature.finish();
                let [first, second, third, up] = times;
                println!("prefix_case {bits} {size} {kind} {digest} {peak} {end} {first} {second} {third} {up}");
            }
        }
    }
}
