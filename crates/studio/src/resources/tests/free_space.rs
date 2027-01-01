//! Free memory can become critical even on an otherwise roomy device.
use super::*;
use mousedraw_canvas::{Brush, Depth, StrokeSpec, Tile, Tiles, Tool, tiles::{EDGE, PIXELS}};
use std::{collections::BTreeSet, sync::Arc};

fn budget(total_mib: u32, available_mib: u32, low: bool) -> crate::Event {
    crate::Event::MemoryBudget { total_mib, available_mib, low }
}

#[test]
fn only_valid_critical_headroom_can_advance_a_verified_write_on_a_large_host() {
    for mobile in [false, true] {
        let temp = tempfile::tempdir().unwrap();
        let mut d = Desk::new(temp.path().to_owned(), mobile, None);
        let settings = d.resources.limits.clone();
        for (total, free, low, advance) in [
            (8192, 191, false, true), (8192, 1, false, true), (8192, 192, false, false),
            (8192, 0, false, false), (8192, 0, true, false), (8192, 191, true, false),
            (0, 0, false, false), (0, 1, false, false), (320, 180, false, false),
        ] {
            d.event(budget(total, free, low));
            assert_eq!(d.prefer_pressure_spill(), advance);
            if advance { assert!(d.hot_history_target() <= 64 * MIB); }
        }
        assert_eq!(d.resources.limits, settings);
        let mut no_disk = settings;
        no_disk.scratch = 0;
        d.resources.configure(no_disk);
        d.event(budget(8192, 2048, false));
        let before = d.hot_history_target();
        d.event(budget(8192, 191, false));
        assert!(!d.prefer_pressure_spill());
        assert_eq!(d.hot_history_target(), before);
    }
}

#[test]
fn a_critical_estimate_keeps_the_first_undo_local_until_a_new_contact() {
    for mobile in [false, true] {
        let temp = tempfile::tempdir().unwrap();
        let mut d = Desk::new(temp.path().to_owned(), mobile, None);
        d.event(budget(8192, 192, false));
        d.poll_resources();
        assert!(!d.low_memory() && !d.resources.compact());
        let hot = d.hot_history_target();
        assert!(hot >= 80 * MIB);
        d.editor = Editor::new(Document::new(32 * EDGE, 20 * EDGE, Depth::Sixteen).unwrap());
        let color = [385, 11, 65001, 72];
        let tile = Tile::from_pixels(vec![color; PIXELS]).unwrap();
        let page = Arc::new(tile.compact_rows().unwrap());
        let mut plane = Tiles::default();
        let keys: BTreeSet<_> = (0..640).map(|i| [i % 32, i / 32]).collect();
        for &key in &keys { plane.set(key, Some(page.clone())); }
        d.editor.edit_plane("paint", plane, keys).unwrap();
        d.poll_resources();
        assert_eq!(d.editor.history_bytes(), 80 * MIB);
        d.event(budget(8192, 191, false));
        d.poll_resources();
        drain(&mut d);
        assert!(!d.low_memory() && d.editor.parked().next().is_none());
        assert_eq!(d.hot_history_target(), 64 * MIB);
        assert!(d.editor.begin(StrokeSpec {
            brush: Brush::studio_default(Tool::Brush), tool: Tool::Brush,
            seed: 1, color: [7, 1, 251, 65535],
        }));
        d.poll_resources();
        drain(&mut d);
        assert!(d.editor.drawing() && d.editor.history_bytes() == 0);
        d.editor.cancel();
        assert_eq!(d.editor.history_cursor(), 1);
        assert!(d.editor.waiting_for(false).is_some());
        d.event(budget(8192, 2048, false));
        d.poll_resources();
        assert_eq!(d.hot_history_target(), hot);
        d.step_history(false);
        drain(&mut d);
        assert!(d.editor.doc().current_plane().is_empty());
        d.step_history(true);
        drain(&mut d);
        assert_eq!(d.editor.doc().current_plane().len(), 640);
        assert_eq!(d.editor.doc().current_plane().pixel(49, 19), color);
        assert!(d.resources.warning.is_empty());
    }
}
