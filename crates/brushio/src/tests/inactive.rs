use super::*;
use mousedraw_ink::{Curve, Sampling};

fn load(raw: &serde_json::Value) -> Preset {
    let file = serde_json::to_vec(&json!({"format":"MouseDrawBrush/1", "brush":raw})).unwrap();
    import("generated.mdbrush", &file).unwrap().remove(0)
}

#[test]
fn material_curves_only_change_the_stroke_when_the_painter_is_live() {
    for painter in [None, Some(false), Some(true)] {
        for advanced in [false, true] {
            let mut raw = json!({
                "name":"合成原始曲线", "tip":"round", "size":24, "hardness":0.62,
                "smoothing":0, "spacing":0.25, "pressureSize":false,
                "dynamics":{
                    "velocitySize":[0,0.75, 0.4,0.75, 0.4,0.75, 1,0.75],
                    "pressureScatter":[0,0.25,1,0.25],
                    "velocityScatter":[0,0.5,1,0.5],
                    "velocityFlow":[0,0.5,1,0.5]
                },
                "advanced":{"enabled":advanced,"transfer":{"enabled":true}}
            });
            if let Some(on) = painter {
                raw["painter"] = json!({"version":1,"enabled":on});
            }
            let enabled = painter == Some(true);
            let p = load(&raw);
            let b = p.for_tool(Tool::Brush);
            assert_eq!(b, legacy_parameters(&raw).unwrap());
            assert!(!b.pressure_size && !b.pressure_opacity);
            assert_eq!(b.dynamics.velocity_flow.sample(0.), 0.5);
            let back: Preset = serde_json::from_slice(&serde_json::to_vec(&p).unwrap()).unwrap();
            if enabled {
                assert!(back.inactive_material.is_none());
                assert_eq!(b.dynamics.velocity_size.sample(0.), 0.25);
                assert_eq!(b.dynamics.pressure_scatter.sample(0.5), 0.75);
                assert_eq!(b.dynamics.velocity_scatter.sample(1.), 0.5);
            } else {
                let saved = back.inactive_material.unwrap();
                assert_eq!(saved.velocity_size.0, [[0.,0.25],[0.4,0.25],[0.4,0.25],[1.,0.25]]);
                assert_eq!(saved.pressure_scatter.sample(0.5), 0.75);
                assert_eq!(saved.velocity_scatter.sample(1.), 0.5);
                assert!(b.dynamics.velocity_size.0.is_empty());
                assert!(b.dynamics.pressure_scatter.0.is_empty());
                assert!(b.dynamics.velocity_scatter.0.is_empty());
            }
            for high in [false,true] {
                let pen = b.clone().for_precision(high);
                if !enabled && !advanced && !high {
                    assert_eq!(pen.sampling, Sampling::Classic);
                }
                let mut field = Field([[[0;4];48];9]);
                let mut stroke = Stroke::new(pen, Tool::Brush, [65535;4], 8);
                let mut marks = stroke.push(InkPoint::new(10.5,4.5,0.25,1), &mut field);
                stroke.push_into(InkPoint::new(22.5,4.5,0.75,4001), &mut field, &mut marks);
                assert_eq!(marks.len(), if enabled {9} else {3});
                assert!(marks.iter().all(|m| m.radius == if enabled { 3. } else { 12. }));
                assert!(marks.iter().all(|m| m.flow == 0.5));
            }
        }
    }
}

#[test]
fn saved_inactive_controls_require_bounded_ordered_coordinates() {
    let mut saved = InactiveMaterial::default();
    saved.velocity_size = Curve(vec![[0.5,0.125];32]);
    let mut ok = serde_json::to_value(&saved).unwrap();
    assert_eq!(serde_json::from_value::<InactiveMaterial>(ok.clone()).unwrap(), saved);
    for invalid in [
        vec![[0.,1.];33], vec![[0.,1.]], vec![[0.9,0.],[0.7,1.]], vec![[0.,0.],[1.,1.01]],
    ] {
        ok["velocity_size"] = json!(invalid);
        assert!(serde_json::from_value::<InactiveMaterial>(ok.clone()).is_err());
        saved.velocity_size = Curve(invalid);
        assert!(serde_json::to_value(&saved).is_err());
    }
}

#[test]
fn desktop_spray_and_fixed_angle_use_the_saved_control_limits() {
    for (rate, expected, degrees, angle) in [
        (0.,1.,-270.,180.),(0.5,1.,-30.,330.),(53.25,53.25,60.,60.),(500.,120.,420.,180.),
    ] {
        let mut raw = json!({"name":"合成传感器", "tip":"round",
            "advanced":{"enabled":true, "paint":{"enabled":true,"airbrush":true,"rate":rate},
                "inputs":{"enabled":true, "fixedAngle":true, "angle":degrees}}});
        let b = load(&raw).for_tool(Tool::Brush);
        assert_eq!(b.airbrush_hz, expected);
        assert!((b.fixed_angle.unwrap().to_degrees() - angle).abs() < 0.0001);
        assert_eq!(b, legacy_parameters(&raw).unwrap());
        raw["advanced"]["paint"]["airbrush"] = json!(false);
        raw["advanced"]["inputs"]["fixedAngle"] = json!(false);
        let b = load(&raw).for_tool(Tool::Brush);
        assert_eq!((b.airbrush_hz, b.fixed_angle), (0., None));
    }
    let native = Brush { airbrush_hz: 220., ..Brush::default() }.normalized();
    assert_eq!(native.airbrush_hz, 220.);
}
