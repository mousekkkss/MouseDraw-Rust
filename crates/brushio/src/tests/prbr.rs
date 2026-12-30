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
fn imported_screen_curves_retain_the_first_word_of_pressure_ink() {
    // Both values collapse to the same f32 in screen coordinates. Their
    // responses straddle the 0.5 / 65535 contact threshold.
    assert_eq!(0.999_992_371_f32, 0.999_992_370_f32);
    for (screen, alpha) in [(0.999_992_371_f64, 0_u16), (0.999_992_370, 1)] {
        let profile = json!([0, screen, 1, screen]);
        let mut raw = simple();
        raw["head-properties"]["flow"] = json!(1.);
        raw["dynamics-properties"] = json!({
            "pressure - effects flow":true, "pressure profile - flow":profile
        });
        let desktop = json!({
            "tip":"round", "size":12, "hardness":0.8, "opacity":1., "flow":1.,
            "pressureSize":false, "pressureOpacity":true, "dynamics":{"flow":profile}
        });
        for brush in [open(&raw).for_tool(Tool::Brush), legacy_parameters(&desktop).unwrap()] {
            let expected = (1. - screen) as f32;
            assert_eq!(brush.dynamics.flow.sample(0.5), expected);
            let saved: Brush = serde_json::from_slice(&serde_json::to_vec(&brush).unwrap()).unwrap();
            assert_eq!(saved, brush);
            let mut field = Field([[[0;4];48];9]);
            let mut stroke = Stroke::new(saved.for_precision(true), Tool::Brush, [65535;4], 19);
            let marks = stroke.push(InkPoint::new(20.5,4.5,0.5,100), &mut field);
            assert_eq!(marks[0].flow, expected);
            assert_eq!(field.0[4][20][3], alpha);
        }
    }
}

#[test]
fn the_original_paint_palette_does_not_change_the_smudge_stencil() {
    use mousedraw_ink::{Contact, Sampling};
    let mut raw = simple();
    assert!(!open(&raw).brush.controls.neutral_smudge);
    raw["jitter-properties"] = json!({"color-hue":0.25});
    let prbr = open(&raw);
    assert!(prbr.brush.controls.neutral_smudge);
    let saved = serde_json::to_vec(&prbr).unwrap();
    let saved:Preset = serde_json::from_slice(&saved).unwrap();
    let mask = saved.for_tool(Tool::Smudge).at_contact(Tool::Smudge, false);
    assert_eq!(mask.hue_jitter,0.);
    assert_eq!(saved.for_tool(Tool::Brush).hue_jitter,prbr.brush.hue_jitter);
    assert!(prbr.brush.hue_jitter>0.);
    for (wet,hue) in [(0.,0.), (0.5,0.), (0.,45.), (0.5,45.)] {
        let mut original = json!({
            "name":"合成湿笔", "tip":"round", "size":24, "flow":1., "hardness":0.65,
            "wet":wet, "hueJitter":hue, "pressureSize":false, "scatter":0.25
        });
        let source = import("legacy.json",&serde_json::to_vec(&original).unwrap()).unwrap().remove(0);
        let b = source.for_tool(Tool::Smudge);
        assert_eq!(b, legacy_parameters(&original).unwrap());
        assert_eq!(b.controls.neutral_smudge,wet>0.||hue>0.);
        for high in [false,true] {
            let smudge = b.clone().at_contact(Tool::Smudge,high);
            assert_eq!((smudge.wetness,smudge.hue_jitter),(0.,0.));
            assert_eq!(smudge.contact, if high {Contact::Fine} else {Contact::Standard});
            assert_eq!(smudge.classic_random,!high);
            for tool in [Tool::Brush,Tool::Eraser] {
                let live = b.clone().at_contact(tool,high);
                assert_eq!((live.wetness,live.hue_jitter),(b.wetness,b.hue_jitter));
                assert_eq!(live.classic_random,wet>0.||!high);
            }
        }
        original["painter"] = json!({"version":1,"enabled":false});
        let forced = legacy_parameters(&original).unwrap().at_contact(Tool::Smudge,true);
        assert_eq!(forced.sampling, Sampling::Classic);
        assert_eq!((forced.wetness,forced.hue_jitter),(0.,0.));
        original["advanced"] = json!({"enabled":true,"shape":{"enabled":true}});
        let advanced = legacy_parameters(&original).unwrap().at_contact(Tool::Smudge,true);
        assert!(!advanced.controls.contact_wash);
        assert_eq!((advanced.wetness,advanced.hue_jitter),(0.,0.));
    }
}

#[test]
fn random_import_follows_the_actual_sampler_including_tool_overrides() {
    use mousedraw_ink::Sampling;
    let mut raw = simple();
    assert!(!open(&raw).brush.controls.match_sampler_random);
    raw["jitter-properties"] = json!({"angle":0.25,"size":0.25,"scatter":0.05,"color-hue":0.25});
    let p = open(&raw);
    let desktop = json!({
        "tip":"round", "size":128, "pressureSize":false, "flow":0.5, "hardness":0.8,
        "angleJitter":45,"sizeJitter":0.25,"scatter":0.05,"hueJitter":45
    });
    for b in [p.for_tool(Tool::Brush),legacy_parameters(&desktop).unwrap()] {
        assert!(b.controls.match_sampler_random);
        for high in [false,true] {
            let resolved = b.clone().for_precision(high);
            assert_eq!(resolved.classic_random, !high);
            assert_eq!(resolved.sampling, if high {Sampling::Native} else {Sampling::Classic});
            assert!(!resolved.controls.match_sampler_random);
        }
    }
    let mut full = desktop;
    full["flow"] = json!(1.);
    full["hardness"] = json!(1.);
    let resolved = legacy_parameters(&full).unwrap().for_precision(true);
    assert_eq!(resolved.sampling, Sampling::Classic);
    assert!(resolved.classic_random);
    full["painter"] = json!({"version":1,"enabled":true,"deposit":"flat",
        "tools":{"erase":{"flow":0.31}}});
    full["name"] = json!("合成分组");
    let p = import("legacy.json", &serde_json::to_vec(&full).unwrap()).unwrap().remove(0);
    assert!(p.for_tool(Tool::Brush).for_precision(false).classic_random);
    assert!(!p.for_tool(Tool::Eraser).for_precision(false).classic_random);
    full["painter"]["enabled"] = json!(false);
    let explicit = legacy_parameters(&full).unwrap();
    assert_eq!(explicit.sampling,Sampling::Classic);
    assert!(explicit.classic_random && !explicit.controls.match_sampler_random);
}

#[test]
fn prbr_opening_a_preset_and_explicitly_loading_a_tool_have_different_flow_floors() {
    let mut raw = simple();
    raw["stroke-properties"] = json!({
        "size-maximum": 0.5, "paint-size":12.5, "paint-opacity":0.79162,
        "erase-size":50, "erase-opacity":0, "blend-size":25, "blend-opacity":0.27213
    });
    raw["blend-properties"] = json!({"flow":0.25});
    for (input, initial, manual, blend) in [
        (0., 0.005, 0.001, 0.001),
        (0.00231, 0.005, 0.00231, 0.001),
        (0.57832, 0.578, 0.57832, 0.14458),
        (0.99976, 1., 0.99976, 0.24994),
    ] {
        raw["head-properties"]["flow"] = json!(input);
        let p = open(&raw);
        let brush = p.for_tool(Tool::Brush);
        assert_eq!((brush.size, brush.opacity, brush.flow), (64., 0.792, initial));
        let saved: Preset = serde_json::from_value(serde_json::to_value(&p).unwrap()).unwrap();
        let slots = saved.prbr_tools.as_deref().unwrap();
        for (i, (size, opacity, flow)) in [
            (64., 0.79162, manual), (256., 0., manual), (128., 0.27213, blend),
        ].into_iter().enumerate() {
            let mut actual = brush.clone();
            slots[i].apply(&mut actual);
            assert_eq!(actual, Brush { size, opacity, flow, ..brush.clone() });
        }
        assert_eq!(saved.for_tool(Tool::Brush), brush);
        assert_eq!(saved.for_tool(Tool::Eraser).flow, manual);
        assert_eq!(saved.for_tool(Tool::Smudge).flow, blend);
    }
    let implicit = open(&simple());
    let tools = implicit.prbr_tools.as_deref().unwrap();
    assert_eq!((tools[1].size, tools[2].size), (20., 20.));
    assert!(implicit.eraser.is_none() && implicit.smudge.is_none());
    assert_eq!(implicit.for_tool(Tool::Smudge).size, 128.);
}

#[test]
fn saved_original_slots_are_bounded_and_never_override_the_active_tool() {
    let raw = json!({"format":"MouseDrawBrush/1","brush":{
        "name":"合成旧参数","tip":"round","size":57,"opacity":0.89123,"flow":0.00981,
        "painter":{"enabled":false, "tools":{
            "paint":{"size":64,"opacity":0.345678},
            "erase":{"size":9999,"opacity":-1,"flow":0},
            "blend":{"size":2,"opacity":0.37,"flow":0.73723}
        }}
    }});
    let p = import("legacy.mdbrush",&serde_json::to_vec(&raw).unwrap()).unwrap().remove(0);
    let mut b = p.for_tool(Tool::Brush);
    assert_eq!((b.size,b.opacity,b.flow),(57.,0.89123,0.00981));
    let tools = p.prbr_tools.as_deref().unwrap();
    tools[0].apply(&mut b);
    assert_eq!((b.size,b.opacity,b.flow),(64.,0.345678,0.00981));
    tools[1].apply(&mut b);
    assert_eq!((b.size,b.opacity,b.flow),(1200.,0.,0.001));
    tools[2].apply(&mut b);
    assert_eq!((b.size,b.opacity,b.flow),(2.,0.37,0.73723));
    let mut saved=serde_json::to_value(&p).unwrap();
    saved.as_object_mut().unwrap().remove("prbr_tools");
    let old:Preset=serde_json::from_value(saved.clone()).unwrap();
    assert!(old.prbr_tools.is_none());
    assert_eq!(old.for_tool(Tool::Brush),p.for_tool(Tool::Brush));
    for n in [0, 2, 4, 100] {
        saved["prbr_tools"]=json!(vec![tools[0];n]);
        assert!(serde_json::from_value::<Preset>(saved.clone()).is_err());
    }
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
