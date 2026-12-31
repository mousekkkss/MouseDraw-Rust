//! A complete, single-worker editor stroke, including the undo record.
//! Inputs and the document are synthetic. No files or rendering adapter.
use super::*;
use std::time::Instant;

fn replay(spec: &StrokeSpec, points: &[InkPoint; 50], grouped: bool) -> (Editor, u128, u128) {
    let mut editor = Editor::new(Document::new(3840, 2160, Depth::Sixteen).unwrap());
    let mut dabs = Vec::new();
    let start = Instant::now();
    assert!(editor.begin(spec.clone()));
    editor.push_into(points[0], &mut dabs);
    let down = start.elapsed().as_nanos();
    let mut ended = None;
    for (i, packet) in points[1..49].chunks_exact(8).enumerate() {
        dabs.clear();
        if grouped && i == 5 {
            ended = editor.try_end_batch_at(packet, points[49], &mut dabs);
            if ended.is_some() {
                break;
            }
        }
        if !grouped || !editor.try_push_batch_into(packet, &mut dabs) {
            for &point in packet {
                editor.push_into(point, &mut dabs);
            }
        }
    }
    assert!(ended.unwrap_or_else(|| editor.end_at(points[49])));
    (editor, down, start.elapsed().as_nanos())
}

#[test]
#[ignore = "release measurement of a 2048 px brush on a 4K document"]
fn synthetic_wide_editor() {
    let points = std::array::from_fn(|i| {
        let t = i as f32 / 49.;
        InkPoint::new(
            1040. + 1760. * t,
            1080. + 42. * (t * 9.5).sin(),
            1.,
            4167 * i as u64,
        )
    });
    for (opacity, hardness) in [(1., 1.), (0.6, 1.), (1., 0.55), (0.62, 0.55)] {
        let spec = StrokeSpec {
            brush: Brush {
                size: 2048.,
                opacity,
                hardness,
                flow: 1.,
                spacing: 0.11,
                stabilization: 0.,
                pressure_size: false,
                pressure_opacity: false,
                ..Brush::studio_default(Tool::Brush)
            },
            tool: Tool::Brush,
            color: [152, 33733, 53028, 65535],
            seed: 15,
        };
        let (serial, _, _) = replay(&spec, &points, false);
        let expected = serial.doc().current_plane();
        assert!(expected.pixel(1900, 1090)[3] > 0);
        let (mut downs, mut strokes) = (Vec::new(), Vec::new());
        for i in 0..11 {
            let (mut editor, down, stroke) = replay(&spec, &points, true);
            assert_eq!(editor.history_bytes(), serial.history_bytes());
            assert!(editor.undo() && !editor.can_undo() && editor.doc().current_plane().is_empty());
            assert!(editor.redo());
            let got = editor.doc().current_plane();
            assert_eq!(got.len(), expected.len());
            for (key, tile) in expected.iter() {
                assert!(
                    got.tile(key).unwrap().pixels() == tile.pixels(),
                    "at {key:?}"
                );
            }
            if i >= 2 {
                downs.push(down);
                strokes.push(stroke);
            }
        }
        downs.sort_unstable();
        strokes.sort_unstable();
        println!(
            "2048px opacity={opacity} hardness={hardness} tiles={} history_bytes={} down_p50_ns={} stroke_p50_ns={}",
            expected.len(),
            serial.history_bytes(),
            downs[4],
            strokes[4]
        );
    }
}
