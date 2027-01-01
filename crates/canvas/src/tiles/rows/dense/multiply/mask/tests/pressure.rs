//! A separate child for each measurement. The two unused mappings withhold
//! address space only. Kernel accounting, page allocation and both production
//! probes operate normally. Disable only the last probe for the COW control.
use super::*;
use memmap2::MmapMut;
use std::{fs::File, io::Read, time::Instant};

const LIMIT_KIB: usize = 512 * 1024;
const EDGE_PX: u32 = 2048;

fn usage() -> (usize, usize, usize) {
    let mut buf = [0; 8192];
    let len = File::open("/proc/self/status").unwrap().read(&mut buf).unwrap();
    let s = std::str::from_utf8(&buf[..len]).unwrap();
    let kib = |name| -> usize {
        s.lines().find_map(|l| l.strip_prefix(name)).unwrap()
            .split_whitespace().next().unwrap().parse().unwrap()
    };
    (kib("VmSize:"), kib("VmRSS:"), kib("VmHWM:"))
}

fn withhold(left_kib: usize) -> MmapMut {
    let size = LIMIT_KIB.checked_sub(usage().0 + left_kib).unwrap();
    MmapMut::map_anon(size * 1024).unwrap()
}

fn image() -> Document {
    let mut doc = Document::new(EDGE_PX, EDGE_PX, Depth::Sixteen).unwrap();
    let pixels = (0..PIXELS).map(|i| {
        let v = (i as u16).wrapping_mul(51797);
        [!v, v.rotate_left(1), v, [0, 1, 51727, 65535][i % 4]]
    }).collect();
    let base = Arc::new(Tile::from_pixels(pixels).unwrap());
    for y in 0..EDGE_PX / SIDE as u32 {
        for x in 0..EDGE_PX / SIDE as u32 {
            doc.active_mut().pixels.set([x, y], Some(base.clone()));
        }
    }
    doc
}

fn editor(doc: &Document) -> Editor {
    MOVES.set(0);
    MASK_PRESSURE.set(None);
    let mut ed = Editor::new(doc.clone());
    let brush = Brush {
        size: 4096., spacing: 0.024, opacity: 0.76, flow: 0.52, hardness: 0.63,
        stabilization: 0., pressure_size: false, pressure_opacity: false, contact: Contact::Fine,
        paint_mode: PaintMode::Color(Blend::Multiply), angle: 0.43, ratio: 0.96,
        tip: Texture::new(97, 89, (0..97*89).map(|i| (i as u16).wrapping_mul(21701)).collect()),
        texture: Texture::new(67, 59, (0..67*59).map(|i| (i as u16).wrapping_mul(23501)).collect()),
        texture_angle: 0.39, texture_strength: 0.81, texture_scale: 1.31,
        ..Brush::studio_default(Tool::Brush)
    };
    assert!(ed.begin(StrokeSpec {
        brush, tool: Tool::Brush, color: [1751, 32133, 27997, 65535], seed: 4005,
    }));
    ed.pack_large_on_release();
    ed
}

fn at(i: u64) -> InkPoint {
    InkPoint::new(919.5 + i as f32 * 53., 977.125 + (i % 3) as f32 * 51., 0.85, 4167 * i)
}

fn down(ed: &mut Editor) -> Tiles {
    assert!(ed.try_push_batch_into(&[at(0)], &mut Vec::new()) && !ed.stroke_refused());
    let held = ed.doc().current_plane().clone();
    assert_eq!(held.len(), (EDGE_PX as usize / SIDE).pow(2));
    assert!(held.iter().all(|(_, p)| p.multiply_tint().is_some()));
    held
}

fn seal(ed: &mut Editor) -> bool {
    ed.try_end_batch_at(&[at(1), at(2), at(3)], at(4), &mut Vec::new()).unwrap()
}

#[test]
#[ignore = "tools/retained-pressure.py uses a separate limited Linux process for every case"]
fn retained_multiply_process() {
    assert_eq!(std::env::var("MD_HOLD_RUN").as_deref(), Ok("512"));
    let _guard = Guard;
    let control = std::env::var("MD_HOLD_COW").unwrap() == "1";
    let gap: usize = std::env::var("MD_HOLD_KIB").unwrap().parse().unwrap();
    let doc = image();
    let mut ed = editor(&doc);
    let mut initial = (gap > 0).then(|| withhold(14 * 1024));
    let before = Instant::now();
    let held = down(&mut ed);
    let down_us = before.elapsed().as_micros();
    // A separate control mimics reclaim between down and lift. Preserve
    // both original mappings for the three original constrained windows.
    if gap >= 6144 { drop(initial.take()); }
    let terminal = (gap > 0).then(|| withhold(gap));
    let (entered, rss, _) = usage();
    if control {
        // The first real probe has already run. Only the second is suppressed.
        MASK_PRESSURE.set(Some([false, false]));
    }
    let started = Instant::now();
    let ok = seal(&mut ed);
    let us = started.elapsed().as_micros();
    let (_, _, peak) = usage();
    drop((initial, terminal));
    assert_eq!(ed.stroke_refused(), !ok);
    let moved = MOVES.get();
    assert_eq!(held.iter().filter(|(_, p)| p.expired_opening()).count(), moved);
    if control || gap == 0 { assert_eq!(moved, 0); }
    // Verify outside the measured interval and after dropping both mappings.
    // The reference uses neither pressure mechanism.
    let mut normal = editor(&doc);
    MASK_PRESSURE.set(Some([false, false]));
    let prefix = down(&mut normal);
    assert!(seal(&mut normal) && !normal.stroke_refused());
    equality(&held, &prefix);
    if ok {
        equality(ed.doc().current_plane(), normal.doc().current_plane());
        assert!(ed.undo());
        equality(ed.doc().current_plane(), doc.current_plane());
        assert!(ed.redo());
        equality(ed.doc().current_plane(), normal.doc().current_plane());
    } else {
        assert!(!ed.can_undo() && !ed.can_redo());
        equality(ed.doc().current_plane(), doc.current_plane());
    }
    equality(&held, &prefix);
    println!("retained gap_kib={gap} cow={} available_kib={} committed={} moved={moved} rss_kib={rss} peak_kib={peak} down_us={down_us} seal_us={us}",
             control as u8, LIMIT_KIB - entered, ok as u8);
}
