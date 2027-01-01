use super::*;
use crate::Dab;

fn stamp() -> Dab {
    let mut pen = Stroke::new(material(), Tool::Brush, INK, 157);
    let mut dabs = Vec::new();
    pen.push_batch_into(&[down()], &mut Sheet::new(), &mut dabs);
    Dab { x: -975.25, y: 63.625, radius: 1024., angle: 0., ratio: 1., color: INK,
        break_before: false, ..dabs[0] }
}

fn raster() -> Raster {
    Raster { memory: StrokeMemory::tracked(), opening_replay: true, ..Default::default() }
}

fn extend(raster: &mut Raster, sheet: &mut Sheet, dab: Dab) {
    struct Clear;
    impl Drop for Clear { fn drop(&mut self) { DEFER_MOTION.set(false); } }
    let _reset = Clear;
    DEFER_MOTION.set(true);
    raster.coated_packet(sheet, &material(), INK, 157, &[dab], false);
}

fn implicit(page: &Page) -> bool {
    matches!(&page.frozen, Some(Stored::Stamp { .. }))
}

#[test]
fn pressure_keeps_the_new_footprint_exact_through_cow_terminal_rows_and_a_stale_reader() {
    let down = stamp();
    for terminal in [false, true] {
        for flow in [0.000001, 0.41] {
            let mut a = raster();
            let mut b = raster();
            let mut gold = Sheet::new();
            let mut screen = Sheet::new();
            let b0 = material();
            a.coated_packet(&mut gold, &b0, INK, 157, &[down], false);
            b.coated_packet(&mut screen, &b0, INK, 157, &[down], false);
            assert!(b.opening_live && !b.pages.is_empty() && b.pages.len() < 16);
            let n = b.pages.len();
            let ink = Dab { x: 73.625, angle: -0.75, mirror: [true, false],
                flow, ceiling: 0.94, ..down };
            a.coated_packet(&mut gold, &b0, INK, 157, &[ink], false);
            extend(&mut b, &mut screen, ink);
            assert_eq!(b.pages.len(), a.pages.len());
            let deferred = b.pages.values().filter(|p| implicit(p)).count();
            assert_eq!(deferred + n, b.pages.len());
            assert!(deferred > 0 && !b.memory.refused());
            assert!(screen.pixels == gold.pixels);
            let old = screen.table.clone();
            let before = screen.pixels.clone();
            for (key, page) in b.pages.iter().filter(|(_, v)| implicit(v)) {
                let mut clone = page.snapshot().unwrap();
                let blocked = StrokeMemory::tracked();
                blocked.refuse();
                assert!(clone.thaw(&blocked).is_none() && implicit(&clone));
                clone.thaw(&b.memory).unwrap();
                let (paint, peaks) = clone.channels();
                let (exact, ceilings) = a.pages[key].channels();
                assert!(paint == exact && peaks == ceilings, "pressure and raw ink must both survive");
            }
            let next = Dab { x: 120.25, y: 48., angle: 0.32,
                mirror: [false, true], flow: 0.77, ceiling: 0.28, ..down };
            a.coated_packet(&mut gold, &b0, INK, 157, &[next], terminal);
            b.coated_packet(&mut screen, &b0, INK, 157, &[next], terminal);
            assert!(!b.memory.refused() && gold.pixels == screen.pixels);
            if !terminal { assert!(!b.pages.values().any(implicit)); }
            drop(b);
            assert!(render(&screen.original, &old) == before);
        }
    }
}

#[test]
fn no_recipe_for_a_lifted_return_or_an_unqualified_tip() {
    let down = stamp();
    for dab in [Dab { x: 17., break_before: true, ..down },
                Dab { x: 117., radius: 475., ..down }] {
        let mut writer = raster();
        let mut screen = Sheet::new();
        writer.coated_packet(&mut screen, &material(), INK, 157, &[down], false);
        extend(&mut writer, &mut screen, dab);
        assert!(writer.pages.len() == 16 && !writer.pages.values().any(implicit));
        assert!(render(&screen.original, &screen.table) == screen.pixels);
    }
}
