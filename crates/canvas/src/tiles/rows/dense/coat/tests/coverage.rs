//! Cold coverage proof and first RGBA16 upload gather. No GPU or file input.
use super::*;
use crate::{Brush, Depth, Document, Editor, InkPoint, StrokeSpec, Tool};
use mousedraw_ink::{Contact, Paper, Texture};
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    hint::black_box,
    sync::atomic::Ordering::Relaxed,
    time::Instant,
};

#[test]
fn coverage_of_last_hole_uses_rounded_alpha_and_preserves_hidden_color() {
    let m = u16::MAX;
    for (a, weight) in [(m, 0), (0, 0), (0, m - 1), (0, m), (32767, m - 1), (32768, m - 1)] {
        let mut pixels = vec![[1603, 535, 63133, m]; PIXELS];
        let last = PIXELS - 1;
        pixels[last][3] = a;
        let mut base = Tiles::default();
        base.set(KEY, Some(Arc::new(Tile::from_pixels(pixels.clone()).unwrap())));
        let mut colors = vec![CLEAR; BLOCK * BLOCK];
        colors[BLOCK * BLOCK - 1] = [6011, 63761, 13237, weight];
        let mut registers = [const { None }; COUNT];
        registers[COUNT - 1] = CoatBlock::new(colors.into_boxed_slice(), None, m);
        let mut live = Tiles::default();
        assert!(live.publish_coat(&base, KEY, registers));
        let tile = page(&live);
        let total = u64::from(a) * u64::from(m - weight) + u64::from(m) * u64::from(weight);
        let alpha = ((total + 32767) / 65535) as u16;
        let coverage = tile.is_opaque();
        assert_eq!(coverage, alpha == m);
        assert_eq!(tile.pixel(last)[3], alpha);
        if weight == 0 { assert_eq!(tile.pixel(last), pixels[last]); }
        assert_eq!(page(&base).pixel(last), pixels[last]);
        assert_eq!(tile.inspect_coat(Coat::opaque_base), Some(a == m));
        assert_eq!(tile.is_opaque(), coverage);
    }
}

#[test]
fn dense_base_probe_uses_only_existing_proofs_and_tracks_detachment() {
    let mut base = Tiles::default();
    let tint = [17, 371, 2378];
    for y in 0..EDGE {
        assert_eq!(base.write_levels(0, y, tint, &[65535; SIDE]), Some(true));
    }
    let mut live = Tiles::default();
    assert!(live.publish_coat(&base, KEY, table(&[0])));
    let first = page(&live).clone();
    // Unknown dense coverage falls back to the normal row scan without
    // taking an extra read lock to populate the base proof.
    assert_eq!(first.inspect_coat(Coat::opaque_base), Some(false));
    assert!(first.is_opaque());
    assert_eq!(first.inspect_coat(Coat::opaque_base), Some(false));
    assert!(page(&base).is_opaque());
    assert_eq!(first.inspect_coat(Coat::opaque_base), Some(true));
    // The old reader keeps the original base. A partial overwrite of a
    // previously proven opaque tile must invalidate the new proof.
    assert_eq!(base.write_levels(EDGE - 1, EDGE - 1, tint, &[123]), Some(true));
    assert!(!page(&base).is_opaque());
    assert!(live.publish_coat(&base, KEY, table(&[0])));
    assert_eq!(page(&live).inspect_coat(Coat::opaque_base), Some(false));
    assert!(!page(&live).is_opaque());
    assert!(first.is_opaque());
    assert_eq!(first.pixel(PIXELS - 1)[3], 65535);
    assert_eq!(page(&live).pixel(PIXELS - 1)[3], 123);
}

// Obtain the real 32x32 register tables once. Republish them against a
// fresh, independent base for each run. No timing includes brush setup.
fn tables(rgb: bool) -> Vec<Table> {
    let mut b = Brush::studio_default(Tool::Brush);
    b.size = 1024.;
    b.minimum_size = 0.53;
    b.opacity = 0.79;
    b.flow = 0.58;
    b.hardness = 0.58;
    b.spacing = 0.085;
    b.stabilization = 0.;
    b.pressure_opacity = true;
    b.contact = Contact::Fine;
    if rgb {
        b.tip = Texture::colored(65, 39, (0..65 * 39).map(|i| {
            let n = (i as u16).wrapping_mul(5021);
            [!n, n.rotate_left(3), n, n.rotate_left(11)]
        }).collect());
        assert!(b.tip.is_some());
    } else {
        b.tip = None;
        b.texture = Texture::new(67, 59, (0..67 * 59)
            .map(|i| (i as u16).wrapping_mul(35023)).collect());
        b.texture_strength = 0.87;
        b.paper = Some(Paper { depth: 0.76, stretch: 1.2 });
        assert!(b.paper_enabled());
    }
    let spec = StrokeSpec { brush: b, tool: Tool::Brush, color: [65535, 2, 23123, 65283], seed: 9123 };
    let mut doc = Document::new(1024, 1024, Depth::Sixteen).unwrap();
    let ground = Arc::new(Tile::from_pixels(vec![[1301, 2483, 541, 65535]; PIXELS]).unwrap());
    for y in 0..8 {
        for x in 0..8 { doc.active_mut().pixels.set([x, y], Some(ground.clone())); }
    }
    let mut ed = Editor::new(doc);
    assert!(ed.begin(spec));
    ed.pack_large_on_release();
    ed.enable_opening_replay();
    let down = InkPoint::new(512., 512., 0.84, 0);
    assert!(ed.try_push_batch_into(&[down], &mut Vec::new()));
    assert!(!ed.stroke_refused());
    let mut tables = Vec::new();
    for (_, p) in ed.doc().current_plane().iter() {
        if Arc::ptr_eq(p, &ground) { continue; }
        let Some(Storage::Dense(page)) = p.storage() else { panic!("missing projected page"); };
        let data = page.encoded.read().unwrap();
        let Some(Samples::Coat(v)) = &*data else { panic!("missing live table"); };
        tables.push(v.blocks.as_ref().clone());
    }
    assert!(!tables.is_empty());
    tables
}

// Preserve the pre-change cold Ordinary/Dense scan for mode zero. Do
// not route it through production coverage, even for a warmed base.
fn original(tile: &Tile) -> bool {
    let Body::Ordinary(cache, Storage::Dense(page)) = &tile.body else { unreachable!() };
    if page.opaque.is_some() || cache.load(Relaxed) != 0 { unreachable!("expected a cold coat"); }
    let data = page.encoded.read().unwrap_or_else(|e| e.into_inner());
    let Some(Samples::Coat(v)) = &*data else { unreachable!() };
    let opaque = v.all(|p| p[3] == u16::MAX);
    drop(data);
    cache.store(if opaque { 2 } else { 1 }, Relaxed);
    opaque
}

fn base_words(case: &str, k: usize) -> Vec<Color> {
    (0..PIXELS).map(|i| {
        let n = (i as u16).wrapping_mul(35291).wrapping_add(k as u16);
        let a = match case {
            "mixed" => if i % 17 == 0 { 0 } else { n.rotate_left(3) },
            "hole" if i == PIXELS - 1 => 0,
            _ => u16::MAX,
        };
        [!n, n, n.rotate_right(7), a]
    }).collect()
}

fn run(blocks: &[Table], oracle: &[Vec<Color>], case: &str, mode: usize, pass: usize, kind: &str) -> u64 {
    let mut base = Tiles::default();
    let mut live = Tiles::default();
    for (i, table) in blocks.iter().enumerate() {
        let key = [i as u32, 0];
        let p = Arc::new(Tile::from_pixels(base_words(case, i)).unwrap());
        if case == "warm" { assert!(p.is_opaque()); }
        base.set(key, Some(p));
        assert!(live.publish_coat(&base, key, table.clone()));
    }
    let mut scratch = vec![CLEAR; PIXELS];
    let mut digest = DefaultHasher::new();
    let (mut proof_ns, mut read_ns, mut reused) = (0u128, 0u128, 0usize);
    for (i, want) in oracle.iter().enumerate() {
        let p = live.tile([i as u32, 0]).unwrap();
        let Body::Ordinary(cache, _) = &p.body else { unreachable!() };
        assert_eq!(cache.load(Relaxed), 0);
        let now = Instant::now();
        let opaque = if mode == 0 { original(p) } else { p.is_opaque() };
        black_box(opaque);
        let after = Instant::now();
        let words = p.rectangle(0..EDGE, 0..EDGE, &mut scratch);
        black_box(words);
        let done = Instant::now();
        proof_ns += after.duration_since(now).as_nanos();
        read_ns += done.duration_since(after).as_nanos();
        // Inspect the base cache only after timing. Raw pages start cold
        // unless deliberately warmed. Mode zero must never consult them.
        let ground = base.tile([i as u32, 0]).unwrap();
        let Body::Ordinary(proof, Storage::Raw(_)) = &ground.body else { unreachable!() };
        let state = proof.load(Relaxed);
        if mode == 0 { assert_eq!(state, if case == "warm" { 2 } else { 0 }); }
        else {
            assert_eq!(state, if matches!(case, "warm" | "cold") { 2 } else { 1 });
            reused += usize::from(state == 2);
        }
        assert_eq!(opaque, want.iter().all(|p| p[3] == u16::MAX));
        assert_eq!(opaque, p.is_opaque());
        assert!(p.has_coat() && p.contiguous_pixels().is_none());
        assert_eq!(words.iter().zip(want).position(|(a, b)| a != b), None);
        assert_eq!(words.len(), want.len());
        words.hash(&mut digest);
        opaque.hash(&mut digest);
    }
    let pages = blocks.len();
    let full = matches!(case, "warm" | "cold");
    assert_eq!(reused, if mode == 1 && full { pages } else { 0 });
    let hash = digest.finish();
    if pass > 0 {
        let total_ns = proof_ns + read_ns;
        eprintln!("coat_proof kind={kind} case={case} mode={mode} pass={pass} pages={pages} reused={reused} proof_ns={proof_ns} read_ns={read_ns} total_ns={total_ns} hash={hash:016x}");
    }
    hash
}

#[test]
#[ignore = "matched cold projected coverage and first upload gather"]
fn paired_opaque_first_read_cost() {
    for kind in ["mono", "rgb"] {
        let blocks = tables(kind == "rgb");
        for case in ["cold", "warm", "mixed", "hole"] {
            let oracle: Vec<_> = blocks.iter().enumerate()
                .map(|(i, table)| expected(&base_words(case, i), table)).collect();
            let mut reference = None;
            for pass in 0..=6 {
                for mode in [pass % 2, 1 - pass % 2] {
                    let hash = run(&blocks, &oracle, case, mode, pass, kind);
                    assert_eq!(hash, *reference.get_or_insert(hash));
                }
            }
        }
    }
}
