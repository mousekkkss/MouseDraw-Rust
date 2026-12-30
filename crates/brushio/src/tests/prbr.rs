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
fn painter_velocity_and_profile_keep_real_spacing_on_a_short_hard_round_contact() {
    for velocity in [true,false] {
        let mut raw=simple();
        raw["head-properties"]=json!({"spacing":0.25,"softness":0,"flow":1});
        raw["stroke-properties"]=json!({"paint-size":1.5625,"paint-opacity":0.79});
        if velocity {
            raw["dynamics-properties"]=json!({
                "velocity - effects size":true,"velocity profile - size":[0,0,1,0.125]
            });
        } else {
            raw["stroke-properties"]["has-size-profile"]=json!(true);
            raw["stroke-properties"]["size-profile"]=json!([0,0,1,0.125]);
        }
        let original=open(&raw);
        let encoded=serde_json::to_value(&original).unwrap();
        let p:Preset=serde_json::from_value(encoded.clone()).unwrap();
        let mut previous=encoded;
        assert_eq!(previous["brush"]["controls"]["painter_stamps"],true);
        previous["brush"]["controls"].as_object_mut().unwrap().remove("painter_stamps");
        let prior:Preset=serde_json::from_value(previous).unwrap();
        for high in [false,true] {
            for tool in [Tool::Brush,Tool::Eraser] {
                let b=p.for_tool(tool).at_contact(tool,high);
                let old=prior.for_tool(tool).at_contact(tool,high);
                assert_eq!((b.size,b.spacing),(16.,0.25));
                assert!(b.controls.painter_stamps && !b.continuous(tool));
                assert!(!b.supports_ink6());
                assert!(old.continuous(tool) && old.supports_ink6());
                assert_eq!(b.clone().at_contact(tool,high),b);
                let initial=if tool==Tool::Eraser {[551,734,25007,65535]} else {[0;4]};
                let color=[1799,5328,19317,65535];
                let down=InkPoint::new(16.5,4.5,1.,1000);
                let paused=InkPoint::new(16.5,4.5,0.75,1250);
                let moved=InkPoint::new(18.5,4.5,1.,1500);
                let up=InkPoint::new(19.5,4.5,1.,1750);
                let mut actual=Field([[initial;48];9]);
                let mut prior_field=Field([[initial;48];9]);
                let mut preview=PreviewSampler::new(b.clone(),tool,color,19,actual.size());
                let mut stroke=Stroke::new(b,tool,color,19);
                let mut former=Stroke::new(old,tool,color,19);
                let (mut dabs,mut shown)=(vec![],vec![]);
                for sample in [down,paused,moved] {
                    preview.push_into(sample,&mut shown);
                    stroke.push_into(sample,&mut actual,&mut dabs);
                    former.push(sample,&mut prior_field);
                    assert_eq!(shown,dabs);
                }
                stroke.finish_at_into(up,&mut actual,&mut dabs);
                preview.finish_at_into(up,&mut shown);
                former.finish_at(up,&mut prior_field);
                assert_eq!(shown,dabs);
                assert_eq!(dabs.len(),1);
                assert_eq!(dabs[0].radius,8.);
                assert_ne!(actual.0[4][16],initial);
                assert_eq!(actual.0[4][25],initial);
                assert_ne!(prior_field.0[4][25],initial);
            }
        }
    }
}

#[test]
fn source_painter_checkbox_and_active_drivers_gate_the_discrete_compatibility_flag() {
    let mut src=json!({
        "tip":"round","size":16.,"hardness":1.,"flow":1.,"spacing":0.25,
        "pressureSize":false,"pressureOpacity":false,"painter":{"version":1,"enabled":true},
        "dynamics":{"velocitySize":[0,0,1,0.125]}
    });
    for high in [false,true] {
        let b=legacy_parameters(&src).unwrap().for_precision(high);
        assert!(b.controls.painter_stamps && !b.continuous(Tool::Brush));
        let mut disabled=b.clone();
        disabled.dynamics.velocity_size=Default::default();
        let disabled=disabled.for_precision(high);
        assert!(!disabled.controls.painter_stamps && disabled.continuous(Tool::Brush));
        assert!(disabled.supports_ink6());
        let mut soft=b.clone();
        soft.hardness=0.85;
        let soft=soft.for_precision(high);
        assert!(!soft.controls.painter_stamps && soft.supports_ink6());
        assert!(!soft.continuous(Tool::Brush));
        assert!(!b.at_contact(Tool::Smudge,high).controls.painter_stamps);
    }
    src["painter"]["enabled"]=json!(false);
    assert!(!legacy_parameters(&src).unwrap().controls.painter_stamps);
    let mut disabled=simple();
    disabled["dynamics-properties"]=json!({
        "velocity - effects size":false,"velocity profile - size":[0,0,1,0.125]
    });
    assert!(!open(&disabled).brush.controls.painter_stamps);
    disabled["dynamics-properties"]=json!({
        "velocity - effects size":true,"velocity profile - size":[0,0,1]
    });
    assert!(!open(&disabled).brush.controls.painter_stamps);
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

#[test]
fn qualified_builtin_sources_do_not_search_archives_by_basename() {
    use mousedraw_ink::{PaperKind, Program};
    for (key, shape) in [
        ("head_charcoal_fine", Program::Charcoal),
        ("brush_head_proko_pencil", Program::Pencil),
        ("head_copic_flat", Program::Marker),
        ("head_ink_bleed", Program::InkWash),
    ] {
        let mut raw = simple();
        raw["source-properties"] = json!({
            "head": format!("org.example.studio:drawable/{key}"),
            "stroke texture": "org.example.studio:raw/texture_4"
        });
        let shadow = alpha_image(&[0, 65535]);
        let data = zip(&[
            ("properties.json", raw.to_string().as_bytes()),
            (&format!("{key}.png"), &shadow),
            ("texture_4.png", &shadow),
        ]);
        let preset = import("example.prbr", &data).unwrap().remove(0);
        assert_eq!(preset.brush.shape, shape.shape());
        assert!(preset.brush.tip.is_none() && preset.brush.texture.is_none());
        assert_eq!(preset.brush.controls.paper_recipe.as_ref().unwrap().source, Some(PaperKind::Fibre));
        let mut regular = raw.clone();
        regular["source-properties"] = json!({"head": key,"stroke texture":"texture_4"});
        for tool in [Tool::Brush, Tool::Eraser, Tool::Smudge] {
            let baseline = open(&regular).for_tool(tool);
            let named = preset.for_tool(tool);
            assert_eq!(named.shape, baseline.shape);
            assert_eq!(named.size, baseline.size);
            assert_eq!(named.flow, baseline.flow);
            assert_eq!(named.opacity, baseline.opacity);
        }
    }
}

#[test]
fn qualified_icons_cannot_be_used_as_custom_images_or_paths() {
    for (field, reference) in [
        ("custom-head", "org.example:drawable/head_copic_flat"),
        ("custom-stroke texture", "org.example:raw/texture_4"),
        ("head", "org.example:drawable/../head_copic_flat"),
        ("head", "file:///head_copic_flat"),
        ("head", "https://example.invalid/head_copic_flat"),
        ("head", "org.example:drawable/a/head_copic_flat"),
        ("head", "org..example:drawable/head_copic_flat"),
        ("stroke texture", "org.example:raw/../texture_4"),
    ] {
        let mut raw = simple();
        raw["source-properties"][field] = json!(reference);
        let bytes = zip(&[("properties.json", raw.to_string().as_bytes())]);
        assert!(import("invalid.prbr", &bytes).is_err());
    }
    let mut raw = simple();
    raw["source-properties"] = json!({
        "head": "org.example:mipmap/head_copic_flat", "custom-head": "tip.png",
        "stroke texture": "org.example:raw/texture_4", "custom-stroke texture": "tip.png"
    });
    let bytes = zip(&[("properties.json", raw.to_string().as_bytes()),
                       ("tip.png", &alpha_image(&[0, 32768, 65535]))]);
    let b = import("custom.prbr", &bytes).unwrap().remove(0).brush;
    assert!(b.tip.is_some() && b.texture.is_some());
}

fn wrapped(properties: &serde_json::Value) -> Vec<u8> {
    serde_json::to_vec(&json!({"format":"MouseDrawBrush/1","brush":properties})).unwrap()
}

#[test]
fn wash_head_retains_explicit_reservoir_and_independent_smudge_controls() {
    use mousedraw_ink::Program;
    let mut raw = simple();
    raw["source-properties"] = json!({"head":"head_ink_bleed"});
    assert_eq!(open(&raw).brush.wetness, 0.63);
    for partial in [
        json!({"mix-wet":true,"mix-in":0.5}),
        json!({"mix-wet":true,"mix-in dilution":null}),
        json!({"mix-wet":true,"mix-in dilution":"invalid"}),
        json!({"mix-wet":false,"mix-in dilution":0.125}),
    ] {
        raw["blend-properties"] = partial;
        assert_eq!(open(&raw).brush.wetness, 0.63);
    }
    for (water, base) in [(0., 0.), (0.625, 0.25)] {
        raw["blend-properties"] = json!({
            "mix-wet":true,"mix-in dilution":water,"mix-in":0.5,"smudge-amount":0.875,
            "strength":0.375
        });
        raw["bleed-properties"] = json!({"bleed-mix":0.125});
        let p = open(&raw);
        let b = p.for_tool(Tool::Brush);
        assert_eq!(b.shape, Program::InkWash.shape());
        assert_eq!(b.wetness, base + 0.125);
        assert!(b.wet_alpha);
        assert_eq!((b.dilution,b.color_pickup,b.pickup_blur), (water as f32,0.5,0.375));
        assert_eq!(b.drag,0.875);
        assert_eq!(p.for_tool(Tool::Smudge).drag,0.5);
        assert!(p.warnings.iter().any(|w| w.contains("内置笔尖")));
        assert!(p.warnings.iter().any(|w| w.contains("湿混色")));
    }
}

#[test]
fn pencil_uses_its_authored_paper_before_any_graphite_fallback() {
    use mousedraw_ink::{PaperKind,Program};
    let mut raw = simple();
    raw["display-name"] = json!("Synthetic Pencil");
    raw["source-properties"] = json!({"head":"brush_head_flat_oval"});
    for (paper, kind) in [
        ("", PaperKind::Graphite),
        ("texture_11", PaperKind::Paper),
        ("sources/texture_4", PaperKind::Fibre),
        ("org.example:raw/brush_texture_smooth_metal", PaperKind::Metal),
    ] {
        raw["source-properties"]["stroke texture"] = json!(paper);
        let b = open(&raw).brush;
        assert_eq!(b.shape, Program::FinePencil.shape());
        assert_eq!(b.controls.paper_recipe.unwrap().source, Some(kind));
    }
    raw["source-properties"]["stroke texture"] = json!("unavailable.png");
    let p = open(&raw);
    assert!(!p.brush.has_paper_source());
    assert!(p.warnings.iter().any(|w| w.contains("未找到内嵌纸纹")));
}

#[test]
fn independent_dynamics_and_head_notices_do_not_mask_each_other() {
    let mut raw = simple();
    raw["source-properties"] = json!({"head":"org.example:drawable/head_copic_flat"});
    let expected = open(&raw).brush;
    raw["dynamics-properties"] = json!({
        "velocity - effects size":true,"velocity profile - size":[0,0,0],
        "pressure - effects flow":true,"pressure profile - flow":[0,1,1]
    });
    let p = open(&raw);
    assert_eq!(p.brush, expected);
    assert_eq!(p.warnings.iter().filter(|s|s.contains("动态曲线")).count(), 1);
    assert_eq!(p.warnings.iter().filter(|s|s.contains("形状参数近似")).count(), 1);
    raw["source-properties"]["head"] = json!("org.example:drawable/unknown_head");
    let p = open(&raw);
    assert!(p.warnings.iter().any(|s|s.contains("圆头参数近似")));
    assert!(!p.warnings.iter().any(|s|s.contains("形状参数近似")));
    raw["source-properties"]["head"] = json!("");
    assert_eq!(open(&raw).warnings.len(), 1);
}

#[test]
fn ignored_paper_curve_does_not_claim_an_absent_texture_was_retained() {
    let mut raw = simple();
    raw["source-properties"] = json!({
        "custom-stroke texture":"sheet.png", "stroke texture - profile":[0,0,1]
    });
    let missing = open(&raw);
    assert!(!missing.brush.has_paper_source());
    assert!(missing.warnings.iter().any(|s|s.contains("已停用")));
    assert!(missing.warnings.iter().any(|s|s.contains("深浅曲线无效")));
    assert!(!missing.warnings.iter().any(|s|s.contains("保留原始纹理")));
    let image = alpha_image(&[0, 121, 65535]);
    let pack = zip(&[("properties.json", raw.to_string().as_bytes()), ("sheet.png", &image)]);
    let loaded = import("x.prbr", &pack).unwrap().remove(0);
    assert_eq!(loaded.brush.texture.as_ref().unwrap().coverage(), &[0, 121, 65535]);
    assert!(loaded.warnings.iter().any(|s|s.contains("深浅曲线无效")));
    assert!(!loaded.warnings.iter().any(|s|s.contains("已停用")));
}

#[test]
fn invalid_selected_resources_fail_before_lookup_in_every_painter_reader() {
    let long = format!("./{}", "x".repeat(641));
    for (field, name) in [
        ("head", "file:///head_ink_bleed"),
        ("head", "org.example:drawable/../head_copic_flat"),
        ("head", r".\tips\..\head_copic_flat"),
        ("head", "org..example:drawable/brush_head_proko_pencil"),
        ("head", "/root/head_charcoal_fine"),
        ("stroke texture", "https://example.invalid/texture_4"),
        ("stroke texture", r"C:\material\texture_4"),
        ("stroke texture", "tiles/thumbnail.png"),
        ("custom-head", "org.example:drawable/head_copic_flat"),
        ("custom-stroke texture", "org.example:raw/texture_4"),
        ("custom-stroke texture", "./items//tile.png"),
        ("custom-stroke texture", "texture/"),
        ("custom-stroke texture", long.as_str()),
    ] {
        let mut raw = simple();
        raw["source-properties"][field] = json!(name);
        let plain = serde_json::to_vec(&raw).unwrap();
        let signed = wrapped(&raw);
        let pack = zip(&[("properties.json", &plain)]);
        let expected = "笔刷素材引用路径无效";
        for (ext, bytes) in [("prbr", &pack), ("json", &plain), ("mdbrush", &signed)] {
            assert_eq!(import(ext, bytes).err().as_deref(), Some(expected), "{ext} {field} {name}");
        }
        for bytes in [&plain, &signed] {
            assert_eq!(crate::migration::backup(bytes).err().as_deref(), Some(expected), "{field} {name}");
        }
        // A broken entry in the old desktop store must not replace a
        // healthy record with the same ID or invalidate its favorite.
        let copied = json!({
            "brushes":[
                {"key":"good","value":{"tip":"round","name":"keep","size":23}},
                {"key":"good","value":{"properties":raw}}
            ],
            "localStorage":{"md:favoriteBrushes":["good"]}
        });
        let restored = crate::migration::backup(&serde_json::to_vec(&copied).unwrap()).unwrap();
        assert_eq!(restored.presets.len(), 1);
        assert_eq!(restored.presets[0].brush.size, 23.);
        assert_eq!(restored.favorites, [0]);
        assert!(restored.warnings.iter().any(|s| s.contains(expected)));
    }
}

#[test]
fn qualified_painter_sources_keep_their_tool_and_precision_across_all_records() {
    let mut raw = simple();
    raw["source-properties"] = json!({
        "head":"org.example:drawable/head_copic_flat", "stroke texture":"org.example:raw/texture_4"
    });
    let plain = serde_json::to_vec(&raw).unwrap();
    let record = wrapped(&raw);
    let expected = open(&raw);
    let desktop = json!({"brushes":{"prbr-1":{"properties":raw}}});
    for preset in [
        import("json", &plain).unwrap().remove(0),
        import("mdbrush", &record).unwrap().remove(0),
        crate::migration::backup(&record).unwrap().presets.remove(0),
        crate::migration::backup(&serde_json::to_vec(&desktop).unwrap()).unwrap().presets.remove(0),
    ] {
        for tool in [Tool::Brush, Tool::Eraser, Tool::Smudge] {
            for high in [false, true] {
                assert_eq!(preset.for_tool(tool).at_contact(tool, high),
                           expected.for_tool(tool).at_contact(tool, high));
            }
        }
    }
}

#[test]
fn normalized_custom_aliases_keep_local_and_parent_priority_with_precise_alpha() {
    let mut raw = simple();
    raw["source-properties"] = json!({
        "head":"org.example:mipmap/head_copic_flat", "custom-head":r".\tips\ink.png",
        "stroke texture":"org.example:raw/texture_4", "custom-stroke texture":"./materials/tile"
    });
    let tip = alpha_image(&[0, 1, 40111, 65535]);
    let paper = alpha_image(&[13, 30501, 65535]);
    let shadow = alpha_image(&[65535, 0]);
    let child = zip(&[
        ("child/properties.json", raw.to_string().as_bytes()),
        ("child/tips/ink.png", &tip),
        ("tips/ink.png", &shadow),
    ]);
    let pack = zip(&[
        ("painter.prbr", &child),
        ("shared/tile.png", &paper),
        ("child/tips/ink.png", &shadow),
    ]);
    let b = import("przp", &pack).unwrap().remove(0).brush;
    assert_eq!(b.tip.as_ref().unwrap().coverage(), &[0, 1, 40111, 65535]);
    assert_eq!(b.texture.as_ref().unwrap().coverage(), &[13, 30501, 65535]);
}
