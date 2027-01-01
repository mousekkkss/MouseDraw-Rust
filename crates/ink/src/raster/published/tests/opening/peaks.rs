//! Compare the packet against separate original deposits with a held
//! preview. Include tiny positive deposits, holes and a changing ceiling.
use super::*;
use crate::Dab;
use crate::raster::coated::FIXED_PEAKS;

#[test]
fn one_peak_per_touched_pixel_keeps_pressure_holes_and_the_stored_prefix() {
    let mut brush = material();
    brush.tip = Texture::colored(97, 89, (0..97*89).map(|i: u16| {
        let word = i.wrapping_mul(2087);
        [word, !word, word.rotate_left(3), if (i % 97) % 4 < 2 { 0 } else { word }]
    }).collect());
    let first = Dab { x: 36., y: 48., angle: 0.11, flow: 0.21, ceiling: 0.79,
        ..pressure::stamp() };
    for (terminal, varying) in [(true, false), (false, false), (true, true), (false, true)] {
        let mut packet = pressure::raster();
        let mut single = pressure::raster();
        let mut full = Sheet::new();
        let mut gold = Sheet::new();
        packet.coated_packet(&mut full, &brush, INK, 157, &[first], false);
        single.coated_packet(&mut gold, &brush, INK, 157, &[first], false);
        let old = full.table.clone();
        let before = full.pixels.clone();
        let run = [0., 0.00000001, 0.68, 0.11, 0.91].map(|flow| Dab {
            x: -1011. + 1624. * flow, y: 63. - 73. * flow,
            angle: flow, ceiling: if varying && flow == 0.68 { 0.991 } else { 0.53 },
            flow, ..first
        });
        FIXED_PEAKS.set(0);
        packet.coated_packet(&mut full, &brush, INK, 157, &run, terminal);
        assert_eq!(FIXED_PEAKS.get() > 0, !varying);
        for (i, dab) in run.iter().enumerate() {
            single.coated_packet(&mut gold, &brush, INK, 157, std::slice::from_ref(dab),
                                 terminal && i + 1 == run.len());
        }
        assert!(!packet.memory.refused() && !single.memory.refused());
        assert!(gold.pixels != before && full.pixels == gold.pixels);
        assert!(render(&full.original, &old) == before);
        if !terminal {
            assert_eq!(packet.pages.len(), single.pages.len());
            for (key, page) in packet.pages.iter() {
                assert!(page.channels() == single.pages[key].channels());
            }
        }
    }
}
