use super::*;

fn simple() -> serde_json::Value {
    json!({
        "display-name": "合成间距",
        "head-properties": {"spacing":0.00549, "softness":0.2, "flow":0.5},
        "stroke-properties": {"paint-size":12.5, "size-maximum":1},
        "source-properties": {}, "dynamics-properties": {}
    })
}

fn open(raw: &serde_json::Value) -> Preset {
    let bytes = zip(&[("properties.json", raw.to_string().as_bytes())]);
    import("generated.prbr", &bytes).unwrap().remove(0)
}

#[test]
fn prbr_spacing_is_rounded_before_the_first_step_at_both_depths() {
    let p = open(&simple());
    assert_eq!((p.brush.size, p.brush.spacing), (128., 0.005));
    for high in [false, true] {
        let b = p.for_tool(Tool::Brush).for_precision(high);
        for (spacing, count) in [(b.spacing, 38), (0.00549, 35)] {
            // Editing the already-imported brush can still use the full
            // precision. Count before the additional lift contact.
            let mut editable = p.clone();
            editable.brush.spacing = spacing;
            let bytes = serde_json::to_vec(&editable).unwrap();
            let saved: Preset = serde_json::from_slice(&bytes).unwrap();
            let pen = saved.for_tool(Tool::Brush).for_precision(high);
            assert_eq!(pen.spacing, spacing);
            let mut field = Field([[[0; 4]; 48]; 9]);
            let mut preview = PreviewSampler::new(pen.clone(), Tool::Brush, [65535; 4], 9, field.size());
            let mut stroke = Stroke::new(pen, Tool::Brush, [65535; 4], 9);
            let (mut shown, mut actual) = (Vec::new(), Vec::new());
            for point in [InkPoint::new(8.5, 4.5, 1., 1), InkPoint::new(32.5, 4.5, 1., 20001)] {
                preview.push_into(point, &mut shown);
                stroke.push_into(point, &mut field, &mut actual);
            }
            assert_eq!(actual, shown);
            assert_eq!(actual.len(), count, "depth16={high}, spacing={spacing}");
            for (n, dab) in actual.iter().enumerate() {
                let distance = f64::from(spacing) * 128. * n as f64;
                assert!((dab.distance - distance).abs() < 0.00001);
            }
        }
    }
}

#[test]
fn prbr_control_boundaries_are_distinct_from_raw_sensor_and_paper_curves() {
    let mut raw = simple();
    raw["head-properties"] = json!({"spacing":0.26049, "softness":0.0054});
    raw["stroke-properties"] = json!({
        "size-maximum":4,"paint-size":99,"blend-size":90,"erase-size":80,"lazy-stroke":1
    });
    let p = open(&raw);
    for tool in [Tool::Brush, Tool::Smudge, Tool::Eraser] {
        let b = p.for_tool(tool);
        assert_eq!((b.size, b.hardness, b.spacing, b.stabilization), (1200., 0.995, 0.26, 0.98));
        for high in [false, true] {
            assert_eq!(b.clone().for_precision(high).continuous(tool), tool != Tool::Smudge);
        }
    }
    raw["head-properties"]["softness"] = json!(0.0056);
    let b = open(&raw).brush;
    assert_eq!(b.hardness, 0.994);
    assert!(!b.continuous(Tool::Brush));
    raw["head-properties"]["angle"] = json!(-0.812);
    raw["stroke-properties"]["lazy-stroke"] = json!(0.5617);
    raw["jitter-properties"] = json!({"angle":0.009,"color-hue":0.126,"scatter":0.59956,"size":0.143256});
    raw["dynamics-properties"] = json!({"pressure - effects size":true,"pressure profile - size":[0,1,0.512345,0.25,1,0]});
    raw["source-properties"] = json!({"stroke texture":"texture_11"});
    raw["texture-properties"] = json!({"angle":1.1, "pressure":0.34321, "scale":0.015});
    raw["blend-properties"] = json!({"mix-wet":true, "mix-in dilution":0.321987});
    let b = open(&raw).brush;
    assert_eq!((b.stabilization, b.scatter, b.size_jitter), (0.562, 0.6, 0.143256));
    assert_eq!((b.angle_jitter, b.hue_jitter), (2_f32.to_radians(), 23_f32.to_radians()));
    assert!((b.angle.to_degrees() - 313.).abs() < 0.0001);
    assert_eq!((b.texture_scale, b.texture_strength), (0.06, 0.751));
    assert!((b.texture_angle.to_degrees() - 63.).abs() < 0.0001);
    assert_eq!(b.paper.unwrap().depth, 0.34321);
    assert_eq!(b.dynamics.size.0[1], [0.512345, 0.75]);
    assert_eq!((b.wetness, b.dilution), (0.129, 0.321987));
}
