//! Synthetic A16 sheets. The shelf is local to each test so an eviction
//! by an unrelated drawing cannot make the cache assertions flaky.
use super::*;
use std::time::Instant;

fn material(w: u32, h: u32) -> Texture {
    let words = (0..w*h).map(|i| {
        (i.wrapping_mul(0x71cd_a927) ^ i.rotate_left(19)) as u16
    }).collect();
    Texture::new(w, h, words).unwrap()
}

fn current(shelf: &Sheets) -> Sheet {
    shelf.0.lock().unwrap().back().unwrap().clone()
}

fn check(shelf: &Sheets, source: &Texture, surface: PaperSurface, depth: f32) -> Sheet {
    let expected = surface.build(source, depth);
    let map = shelf.prepare(source, Treatment::new(surface, depth));
    assert!(map.coverage() == expected.coverage());
    map.prepare();
    expected.prepare();
    for level in 0..=8 {
        assert!(map.mip(level) == expected.mip(level));
    }
    current(shelf)
}

#[test]
fn only_changed_sheet_stages_are_rebuilt_across_threads() {
    let shelf = Sheets::default();
    let source = material(509, 139);
    let mut style = PaperSurface { softness: 0.35, structure: 0.31, invert: false };
    let first = check(&shelf, &source, style, 0.41);
    style.softness = 0.42;
    let alias = std::thread::scope(|s| {
        s.spawn(|| check(&shelf, &source, style, 0.41)).join().unwrap()
    });
    assert_eq!(alias.map.preview_key(), first.map.preview_key());
    assert_eq!(first.key.radius, 2);

    for i in 0..3 {
        match i {
            1 => style.structure = 0.29,
            2 => style.invert = true,
            _ => {}
        }
        let last = current(&shelf);
        let changed = check(&shelf, &source, style, 0.73);
        assert!(Arc::ptr_eq(&first.base, &changed.base));
        assert!(Arc::ptr_eq(&first.blur.as_ref().unwrap().1, &changed.blur.as_ref().unwrap().1));
        assert_ne!(last.map.preview_key(), changed.map.preview_key());
        assert!(last.map.coverage() != changed.map.coverage());
    }
    style.softness = 0.78;
    let another = check(&shelf, &source, style, 0.73);
    assert!(Arc::ptr_eq(&first.base, &another.base));
    assert_eq!(another.key.radius, 4);
    assert!(!Arc::ptr_eq(&first.blur.unwrap().1, &another.blur.unwrap().1));
    style.softness = 0.;
    let sharp = check(&shelf, &source, style, 0.73);
    assert_eq!(sharp.key.radius, 0);
    assert!(Arc::ptr_eq(&sharp.base, &first.base));
    assert_eq!(source, material(509, 139));
}

#[test]
fn distinct_owners_are_bounded_and_simultaneous_edits_never_borrow_other_settings() {
    let shelf = Sheets::default();
    let images = [material(360, 5), material(15, 367), material(107, 153)];
    let style = PaperSurface { structure: 0.893, ..Default::default() };
    let key = Treatment::new(style, 0.27);
    let witness = images[1].preview_owner();
    let a = shelf.prepare(&images[0], key);
    let b = shelf.prepare(&images[1], key);
    assert_eq!(a.preview_key(), shelf.prepare(&images[0], key).preview_key());
    shelf.prepare(&images[2], key);
    assert_eq!(shelf.0.lock().unwrap().len(), 2);
    let replacement = shelf.prepare(&images[1], key);
    assert_ne!(replacement.preview_key(), b.preview_key());
    assert!(replacement.coverage() == b.coverage());

    let source = &images[1];
    std::thread::scope(|s| {
        for (softness, depth) in [(0.1, 0.91), (0.93, 0.37)] {
            let shelf = &shelf;
            s.spawn(move || {
                let edited = PaperSurface { softness, ..style };
                let map = shelf.prepare(source, Treatment::new(edited, depth));
                assert!(map.coverage() == edited.build(source, depth).coverage());
            });
        }
    });
    drop(images);
    assert!(witness.upgrade().is_none());
    let replacement = material(15, 369);
    let _ = check(&shelf, &replacement, style, 0.27);
    assert_eq!(shelf.0.lock().unwrap().len(), 1);
}

#[test]
#[ignore = "paired material edit timing with synthetic A16 input, release only"]
fn paired_sheet_controls() {
    let source = material(2049, 1021);
    for control in ["depth", "structure", "radius", "same_radius"] {
        let shelf = Sheets::default();
        let mut series = [Vec::new(), Vec::new()];
        for cycle in 0..13 {
            let mut style = PaperSurface { softness: 0.63, structure: 0.38, invert: false };
            let mut depth = 0.39;
            let slider = 0.18 + cycle as f32 * 0.047;
            match control {
                "depth" => depth = slider,
                "structure" => style.structure = slider,
                "radius" => style.softness = if cycle % 2 == 0 { 0.12 } else { 0.87 },
                _ => style.softness = 0.56 + slider * 0.08,
            }
            let mut maps = Vec::new();
            for arm in [cycle % 2, 1 - cycle % 2] {
                let start = Instant::now();
                let map = if arm == 0 { style.build(&source, depth) }
                    else { shelf.prepare(&source, Treatment::new(style, depth)) };
                let elapsed = start.elapsed().as_nanos();
                maps.push(map);
                if cycle >= 2 { series[arm].push(elapsed); }
            }
            assert!(maps[0].coverage() == maps[1].coverage());
        }
        for times in &mut series { times.sort_unstable(); }
        println!("measurement sheet_controls control={control} source=2049x1021 repetitions=11 prior_p50_ns={} current_p50_ns={} prior_p95_ns={} current_p95_ns={} pixels=65536",
            series[0][5], series[1][5], series[0][10], series[1][10]);
    }
}
