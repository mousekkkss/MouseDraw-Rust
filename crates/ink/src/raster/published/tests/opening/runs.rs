//! Keep the single-block reference for gaps, delayed readers, stale
//! coordinates and brush changes. Compare full rows and odd rectangles.
use super::*;

pub(super) fn check(table: &Table, base: &[Color], expected: &[Color]) {
    for cols in [0..W, 17..113, 31..33, 4..76, 95..W] {
        for y in 0..W {
            let row = y * W;
            let mut words = [INK; W];
            words.copy_from_slice(&base[row..row + W]);
            let mut x = cols.start;
            while x < cols.end {
                let slot = y / SIDE * 4 + x / SIDE;
                let n = if let Some(b) = &table[slot] {
                    b.compose_run(y % SIDE * SIDE + x % SIDE,
                        &table[slot + 1..y / SIDE * 4 + 4], &mut words[x..cols.end])
                } else {
                    (SIDE - x % SIDE).min(cols.end - x)
                };
                assert!(n > 0 && x + n <= cols.end);
                x += n;
            }
            assert_eq!(&words[cols.clone()], &expected[row + cols.start..row + cols.end]);
            assert_eq!(&words[..cols.start], &base[row..row + cols.start]);
            assert_eq!(&words[cols.end..], &base[row + cols.end..row + W]);
        }
    }
}

#[test]
fn run_stops_at_a_held_block_gap_coordinate_change_or_another_contact() {
    let (stroke, view) = start(material(), down());
    let (other, alternate) = start(material(), moved());
    let mut held = view.table.clone();
    held[1].as_mut().unwrap().hold_opening();
    let n = |t: &Table| {
        t[0].as_ref().unwrap().compose_run(17, &t[1..4], &mut [INK; 96])
    };
    assert_eq!(n(&view.table), 15);
    drop((stroke, other));
    // held[1] keeps the raw buffer in view.table[1] alive too.
    assert_eq!(n(&view.table), 15);
    check(&held, &view.original, &view.pixels);
    drop(held);
    assert_eq!(n(&view.table), 96);
    check(&view.table, &view.original, &view.pixels);
    for slot in [None, alternate.table[2].clone(), view.table[3].clone(), view.table[6].clone()] {
        let mut gap = view.table.clone();
        gap[2] = slot;
        assert_eq!(n(&gap), 47);
        check(&gap, &view.original, &render(&view.original, &gap));
    }
}
