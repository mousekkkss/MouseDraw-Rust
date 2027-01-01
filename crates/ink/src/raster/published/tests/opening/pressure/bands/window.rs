//! Materialized blocks keep their exact unprojected channels. Only the
//! implicit tail may carry a shared recipe across multiple motion packets.
use super::*;

#[test]
fn windowed_bands_keep_rgb_registers_and_only_advance_the_implicit_tail() {
    let b = Brush { size: 4096., ..material() };
    let first = Dab { x: 96.25, y: 201.125, radius: 2048., angle: 0.37, ..stamp() };
    let marks = [
        first,
        Dab { x: 487.25, angle: -0.17, flow: 0.58, ceiling: 0.29, ..first },
        Dab { x: 1636.4, angle: 0.067, flow: 0.000001, ceiling: 0.98, ..first },
        Dab { x: 992.5, flow: 0.31, ceiling: 0.63, mirror: [true, false], ..first },
        Dab { y: 31.75, flow: 0.49, mirror: [false, true], ..first },
        Dab { x: 43.75, angle: 0.7, flow: 0.73, ceiling: 0.42, ..first },
        Dab { x: 66.25, angle: -0.84, flow: 0.53, ..first },
    ];
    for (real, terminal) in [(1, false), (2, true)] {
        let mut a = Raster { memory: StrokeMemory::tracked(), ..Default::default() };
        let mut t = raster();
        t.budget_opening = true;
        t.opening_window = true;
        let mut gold = Bands::new();
        let mut seen = Bands::new();
        let mut history = Vec::new();
        // Take a real read lease while the writer detaches the raw pigment.
        let mut held = None;
        let mut i = 0;
        for end in [1, 2, 4, 6] {
            a.coated_packet(&mut gold, &b, INK, 157, &marks[i..end], false);
            mixed(real * EDGE, || t.coated_packet(&mut seen, &b, INK, 157, &marks[i..end], false));
            seen.check(&gold);
            let prior = t.opening_live.as_ref().expect("motion did not expand the tail");
            assert!(!t.wholly_deferred(prior));
            assert!(t.carries_opening(prior, mul(crate::color::unit(b.opacity), INK[3])));
            assert!(!t.carries_opening(prior, 0));
            assert_eq!(t.pages.len(), a.pages.len());
            for (key, page) in t.pages.iter() {
                assert_eq!(implicit(page), key.1 >= real * EDGE / SIDE as u32);
                let mut v = page.snapshot().unwrap();
                v.thaw(&t.memory).unwrap();
                assert!(v.channels() == a.pages[key].channels(), "prefix length {end}");
            }
            if end == 1 { held = seen.0[0].table[1].as_ref().unwrap().lease_opening(); }
            assert!(held.is_some());
            history.push((seen.frame(), gold.0.each_ref().map(|s| s.pixels.clone())));
            i = end;
        }
        for (writer, view) in [(&mut t, &mut seen), (&mut a, &mut gold)] {
            mixed(0, || writer.coated_packet(view, &b, INK, 157, &marks[i..], terminal));
            assert!(writer.opening_live.is_none() && !writer.memory.refused());
        }
        seen.check(&gold);
        drop((held, t));
        for (frames, expected) in history {
            for ((frame, words), band) in frames.iter().zip(&expected).zip(&seen.0) {
                assert!(render(&band.original, frame) == *words);
                super::super::super::runs::check(frame, &band.original, words);
            }
        }
    }
}
