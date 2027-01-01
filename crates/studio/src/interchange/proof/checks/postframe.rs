use super::*;
#[path = "../../../../../output/src/tests/boundary.rs"]
mod boundary;

fn samples(edge: u32) -> [(u32, [u8; 4]); 5] {
    [
        (0, [51, 27, 160, 0]),
        (127, [66, 243, 1, 1]),
        (128, [75, 161, 99, 128]),
        (129, [23, 103, 45, 255]),
        (edge * edge - 1, [5, 7, 9, 214]),
    ]
}

fn scene(edge: u32) -> Document {
    let mut doc = Document::new(edge, edge, Depth::Sixteen).unwrap();
    doc.paper = None;
    for (i, rgba) in samples(edge) {
        doc.active_mut().pixels.row_mut(i % edge, i / edge, edge)[0] =
            mousedraw_canvas::rgba16(rgba);
    }
    doc
}

fn key(edge: u32) -> Key {
    Key { recipe: Batch::default(), index: 0, pair: true, full: true, edge }
}

fn check(shot: Shot, edge: u32) {
    assert_eq!(shot.size, [edge, edge]);
    assert!(shot.bytes.is_some_and(|n| n > 0));
    let area = (edge * edge) as usize;
    for image in [shot.original.unwrap(), shot.output] {
        assert_eq!(image.size, [edge as usize; 2]);
        assert_eq!(image.pixels.len(), area);
        let mut points = samples(edge).into_iter().peekable();
        for (i, &p) in image.pixels.iter().enumerate() {
            let [r, g, b, a] = if points.peek().is_some_and(|&(at, _)| at as usize == i) {
                points.next().unwrap().1
            } else { [0; 4] };
            assert_eq!(p, egui::Color32::from_rgba_unmultiplied(r, g, b, a), "pixel {i}");
        }
        assert!(points.next().is_none());
    }
}

#[test]
#[ignore = "paired 2048px proof with one complete RGBA preview plus only 4 MiB to spare"]
fn paired_rgba() {
    const SIDE: u32 = 2048;
    const FRAME: usize = 4 * (SIDE * SIDE) as usize;
    for (name, spare) in [("rgba_control", 128), ("rgba_tight", 20)] {
        let case = boundary::Case {
            test: "interchange::proof::checks::postframe::paired_rgba",
            name, request: FRAME, file: None, pixels: 2 * (SIDE * SIDE) as usize,
            icc: 0, headroom: spare * MIB, allow_refusal: spare == 20,
        };
        case.run(|| scene(SIDE), |doc| {
            let ctx = Work::standalone();
            match work(doc, key(SIDE), 192 * MIB, &ctx) {
                Ok(shot) => { check(shot, SIDE); true }
                Err(e) => {
                    assert_eq!(e, "校样预览内存不足，请直接导出");
                    // The process must remain usable after an allocation
                    // refusal. Exercise the same import and comparison path.
                    check(work(scene(16), key(16), 192 * MIB, &ctx).unwrap(), 16);
                    false
                }
            }
        }, |_| {});
    }
}

#[test]
#[ignore = "two 16 MiB egui images fit, but not a third full-size RGBA conversion buffer"]
fn paired_two_frames() {
    const SIDE: u32 = 2048;
    let case = boundary::Case {
        test: "interchange::proof::checks::postframe::paired_two_frames",
        name: "rgba_two_frames_tight", request: 4 * (SIDE * SIDE) as usize,
        file: None, pixels: 2 * (SIDE * SIDE) as usize,
        icc: 0, headroom: 40 * MIB, allow_refusal: false,
    };
    case.run(|| scene(SIDE), |doc| {
        let shot = work(doc, key(SIDE), 192 * MIB, &Work::standalone()).unwrap();
        check(shot, SIDE);
        true
    }, |_| {});
}
