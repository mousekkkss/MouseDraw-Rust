//! The hosted workflow compares each final document digest on three targets.
//! Input points are binary fractions so the inputs themselves do not depend
//! on a platform math library. All pixels and tool data are generated here.
use mousedraw_canvas::{Brush, Depth, Document, Editor, InkPoint, Selection, StrokeSpec, Tool};
use mousedraw_coop::{DEFAULT_BUDGET, Replay};
use mousedraw_delta::{diff, digest, strict};
use mousedraw_ink::{Driver, InputSource, Texture, TipShape};

fn backdrop(depth: Depth) -> Document {
    let mut doc = Document::new(326, 217, depth).unwrap();
    // Include nonuniform, partially transparent colour, tails and hidden RGB.
    for y in 0..217u32 {
        let mut x = 0;
        while x < 326 {
            let row = doc.active_mut().pixels.row_mut(x, y, 326);
            let count = row.len().min((326 - x) as usize);
            for px in &mut row[..count] {
                let f = x * 179 + y * 247;
                *px = [f, f * 7, f * 43, if x % 19 == 0 { 0 } else { 20480 + f % 45055 }]
                    .map(|n| match depth {
                        Depth::Eight => (n as u16 / 257) * 257,
                        Depth::Sixteen => n as u16,
                    });
                x += 1;
            }
        }
    }
    doc
}

fn position(i: u32) -> InkPoint {
    let t = i.min(48);
    let j = match t {
        13..=16 => 12,
        30..=32 => 29,
        _ => t,
    };
    let bend = (j % 18).abs_diff(9);
    let mut p = InkPoint::new(
        10.125 + j as f32 * 6.25,
        70.5 + bend as f32 * 8.125 + (j % 4) as f32 * 0.125,
        (5 + (j * 5) % 26) as f32 / 32.,
        765_432 + i as u64 * 4167,
    );
    p.tilt_x = ((j % 7) as f32 - 3.) / 8.;
    p.tilt_y = -0.375;
    p.azimuth = 0.25 + j as f32 / 32.;
    p
}

fn scenario(name: &str) -> Replay {
    let tool = match name {
        "erase" => Tool::Eraser,
        "smudge" => Tool::Smudge,
        _ => Tool::Brush,
    };
    let mut b = Brush::studio_default(tool);
    b.size = 13.;
    b.opacity = 0.79;
    b.spacing = 0.14;
    match name {
        "solid" => b.opacity = 1.,
        "pen" | "mask" => (),
        "marker" => {
            b.size = 126.;
            b.shape = TipShape::Rectangle;
            b.ratio = 0.3125;
            b.angle = 0.375;
            b.flow = 0.64;
        }
        "graphite" => {
            b.size = 41.;
            b.pressure_opacity = true;
            b.size_jitter = 0.125;
            b.angle_jitter = 0.15;
            b.scatter = 0.18;
            b.texture = Texture::new(3, 2, vec![232, 62430, 33145, 5687, 46384, 49219]);
            b.texture_strength = 0.72;
        }
        "flat" => {
            b.size = 74.;
            b.flat_deposit = true;
            b.flow = 0.041;
            b.hardness = 0.21;
        }
        "air" => {
            b.size = 53.;
            b.hardness = 0.;
            b.airbrush_hz = 180.;
            b.flow = 0.26;
            b.spray_flow = 0.23;
        }
        "speed" | "spacing" => {
            b.size = 16.;
            b.hardness = 1.;
            b.stabilization = 0.;
            b.speed_damping = 0.5;
            b.speed_limit = 1.;
            b.pressure_size = false;
            b.controls.size.push(Driver {
                source: InputSource::Speed, invert: true, ..Default::default()
            });
            b.controls.painter_stamps = name == "spacing";
        }
        "erase" => {
            b.size = 57.;
            b.ratio = 0.625;
            b.follow_direction = true;
        }
        "smudge" => {
            b.size = 74.;
            b.sample_lower = true;
            b.smudge_strength = 0.67;
        }
        "wide" => {
            b.size = 512.;
            b.hardness = 0.55;
            b.opacity = 0.62;
        }
        _ => unreachable!(),
    }
    Replay {
        layer: 1,
        mask: name == "mask",
        spec: StrokeSpec {
            tool,
            seed: 137,
            color: [2017, 16667, 50663, 65535],
            brush: b.normalized(),
        },
        points: (0..49).map(position).collect(),
        up: Some(position(49)),
    }
}

#[test]
#[ignore = "synchronized x64 and ARM64 runners compare all 24 outputs"]
fn compare_native_strokes() {
    for depth in [Depth::Eight, Depth::Sixteen] {
        let base = backdrop(depth);
        for name in [
            "solid", "pen", "marker", "graphite", "flat", "air", "speed", "spacing",
            "erase", "smudge", "wide", "mask",
        ] {
            let mut doc = base.clone();
            if name == "wide" {
                doc.selection = Some(Selection::rectangle(doc.dimensions(), [31, 23], [294, 181]));
            }
            let mut editor = Editor::new(doc);
            if name == "mask" {
                editor.add_mask(true).unwrap();
            }
            let original = editor.doc().clone();
            let initial = digest(&original).unwrap();
            let stroke = scenario(name);
            assert!(editor.begin(stroke.spec.clone()));
            for &point in &stroke.points {
                editor.push(point);
            }
            assert!(editor.end_at(stroke.up.unwrap()), "{depth:?} {name}");
            let expected = digest(editor.doc()).unwrap();
            assert_ne!(initial, expected, "no pixel change for {name}");
            let delta = diff(&original, editor.doc(), DEFAULT_BUDGET).unwrap();
            assert_eq!(digest(&strict(&original, &delta, DEFAULT_BUDGET).unwrap()).unwrap(), expected);
            if stroke.portable() {
                let bytes = postcard::to_allocvec(&stroke).unwrap();
                let decoded: Replay = postcard::from_bytes(&bytes).unwrap();
                assert_eq!(digest(&decoded.apply(&original).unwrap()).unwrap(), expected);
            }
            assert!(editor.undo());
            assert_eq!(digest(editor.doc()).unwrap(), initial);
            assert!(editor.redo());
            assert_eq!(digest(editor.doc()).unwrap(), expected);
            let hex: String = expected.iter().map(|v| format!("{v:02x}")).collect();
            println!("DOCUMENT {depth:?} {name} {hex}");
        }
    }
}
