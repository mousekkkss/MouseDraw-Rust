use super::*;
use mousedraw_canvas::{Depth,Document,Selection,StrokeSpec,Brush,Tool,EDGE};
use serde_json::json;
use std::sync::Arc;
const BUDGET:usize=64<<20;
fn sample()->Document{Document::new(13,7,Depth::Sixteen).unwrap()}
fn recipe(steps:Vec<Step>)->Recipe{Recipe{steps,..Recipe::new("合成动作")}}
fn play(steps:Vec<Step>)->Document{run(sample(),recipe(steps),Colors::default(),BUDGET,&Context::standalone()).unwrap()}
fn cmd(id:&str)->Step{Step::command(id,id)}
fn fill()->Step{Step::new("颜色",json!({"kind":"fill","rgba16":[1001,12345,65432,65535]}))}

#[test]
fn v1_import_separates_bookmarks_and_disables_unknown_commands(){
    let bytes=Book::default().encode().unwrap();
    let mut book=Book::read(&bytes,false).unwrap();
    let item=book.selected_mut().unwrap();
    item.key="Ctrl+Shift+F11".into();
    item.steps.push(Step{enabled:true,op:Arc::new(json!({"kind":"command","id":"open"})),..cmd("copy")});
    let bytes=book.encode().unwrap();
    let stored=Book::read(&bytes,false).unwrap();
    assert_eq!(stored.selected().unwrap().key,"Ctrl+Shift+F11");
    let mut extra=Book::read(&bytes,true).unwrap();
    assert_eq!(extra.unsupported(),1);
    assert_ne!(extra.selected,book.selected);
    assert!(extra.selected().unwrap().key.is_empty());
    assert!(!extra.selected().unwrap().steps.last().unwrap().enabled);
    extra.merge(stored).unwrap();
    assert_eq!(extra.count(),6);
    assert!(valid_key("Alt+F12"));
    assert!(!valid_key("F01"));
    assert!(!valid_key("F13"));
}
#[test]
fn malformed_structures_and_external_operations_never_dispatch(){
    for data in [b"{}".as_slice(),br#"{"version":1,"sets":[]}"#,br#"{"version":2,"sets":[{"items":[]}]}"#]{
        assert!(Book::read(data,true).is_err());
    }
    assert!(Book::read(&[b'[';60],true).is_err());
    for name in ["network","script","saveAs","print","launch","run_command","pasteFile","open"]{
        let mut s=Step::new("未知",json!({"kind":name,"path":"synthetic.txt"}));
        assert!(!s.available());s.enabled=true;
        assert!(run(sample(),recipe(vec![s]),Colors::default(),BUDGET,&Context::standalone()).is_err());
    }
}
#[test]
fn pauses_resume_once_and_original_is_not_touched(){
    let d=sample();
    let mut step=fill();step.ask=true;
    let r=recipe(vec![step,Step::new("确认",json!({"kind":"stop","resume":true})),cmd("right")]);
    let mut p=Playback::new(d.clone(),r,Colors::default(),0,false).unwrap();
    let ctx=Context::standalone();
    assert_eq!(p.advance(&ctx,BUDGET,false,false,false).unwrap(),Pause::Prompt);
    assert_eq!(p.position(),(0,3));
    assert_eq!(p.advance(&ctx,BUDGET,true,true,false).unwrap(),Pause::Delay);
    assert_eq!(p.advance(&ctx,BUDGET,false,false,false).unwrap(),Pause::Prompt);
    assert_eq!(p.position(),(1,3));
    assert_eq!(p.advance(&ctx,BUDGET,false,true,false).unwrap(),Pause::Complete);
    let result=p.finish().unwrap();
    assert_eq!(result.dimensions(),[7,13]);
    assert_eq!(result.active_layer().pixels.pixel(0,0),[1001,12345,65432,65535]);
    assert_eq!(d.stored_tiles(),0);
    assert_eq!(d.dimensions(),[13,7]);
}
#[test]
fn runtime_errors_and_partial_sessions_cannot_commit(){
    let ctx=Context::standalone();
    let original=sample();
    let mut player=Playback::new(original.clone(),recipe(vec![fill(),cmd("paste")]),Colors::default(),0,false).unwrap();
    assert!(player.advance(&ctx,BUDGET,false,false,false).is_err());
    assert!(player.finish().is_err());
    assert!(run(original.clone(),recipe(vec![fill()]),Colors::default(),1,&ctx).is_err());
    assert_eq!(original.stored_tiles(),0);
    assert!(run(original,recipe(vec![cmd("paste")]),Colors::default(),BUDGET,&ctx).is_err());
}
#[test]
fn v1_alpha_bytes_cross_tile_boundary_and_detect_truncation(){
    let ctx=Context::standalone();
    let size=[EDGE+7,3];
    let mut mask=Selection::new(size,0);
    mask.row_mut(EDGE-1,1)[0]=178;
    mask.row_mut(EDGE,1)[0]=53248;
    let mut encoded=store_mask(&mask,BUDGET,&ctx).unwrap();
    assert_eq!(encoded["depth"],16);
    let op=json!({"kind":"selection","source":"alpha","mode":"replace","area":encoded});
    let doc=Document::new(size[0],size[1],Depth::Sixteen).unwrap();
    let new=run(doc.clone(),recipe(vec![Step::new("选区",op)]),Colors::default(),BUDGET,&ctx).unwrap();
    let got=new.selection.unwrap();
    assert_eq!(got.value(EDGE-1,1),178);
    assert_eq!(got.value(EDGE,1),53248);
    assert_eq!(got.value(EDGE,2),0);
    encoded["alpha"]="AAAA".into();
    let op=json!({"kind":"selection","source":"alpha","mode":"replace","area":encoded});
    assert!(run(doc,recipe(vec![Step::new("损坏",op)]),Colors::default(),BUDGET,&ctx).is_err());
    let exact=Selection::new(size,257);
    assert!(store_mask(&exact,BUDGET,&ctx).unwrap()["depth"].is_null());
    assert!(store_mask(&exact,1,&ctx).is_err());
}
#[test]
fn percent_region_and_channel_roundtrip_limit_fill(){
    let doc=play(vec![
        Step::new("矩形",json!({"kind":"region","shape":"rect","points":[{"x":0,"y":0},{"x":50,"y":100}],"percent":true,"mode":"replace","antialias":true})),
        Step::new("存储",json!({"kind":"saveSelection","name":"通道","mode":"replace"})),
        cmd("none"),
        Step::new("载入",json!({"kind":"selection","source":"stored","name":"通道","mode":"replace"})),
        fill()
    ]);
    assert_eq!(doc.active_layer().pixels.pixel(1,3),[1001,12345,65432,65535]);
    assert_eq!(doc.active_layer().pixels.pixel(12,2)[3],0);
    assert!((32000..33500).contains(&doc.active_layer().pixels.pixel(6,1)[3]));
}
#[test]
fn multi_layer_properties_and_local_clipboard(){
    let d=play(vec![fill(),cmd("copy"),cmd("paste"),cmd("allLayers"),
        Step::new("降低不透明度",json!({"kind":"layer","patch":{"opacity":0.5,"blend":"multiply"}}))]);
    assert_eq!(d.layers.len(),2);
    assert!(d.layers.iter().all(|l|l.opacity==32768&&l.blend.code()=="multiply"));
    assert_eq!(d.active_layer().pixels.pixel(3,4),[1001,12345,65432,65535]);
}
#[test]
fn relative_size_and_affine_selection_are_bounded(){
    let d=play(vec![Step::new("调整大小",json!({"kind":"resize","mode":"percent","width":200,"height":200})),cmd("all"),
        Step::new("移动选区",json!({"kind":"moveSelection","x":2,"y":0}))]);
    assert_eq!(d.dimensions(),[26,14]);
    let mask=d.selection.unwrap();
    assert_eq!(mask.value(0,0),0);
    assert_eq!(mask.value(2,0),65535);
}
#[test]
fn forty_thousand_old_samples_keep_the_last_contact_and_obey_the_budget() {
    use serde_json::Value;
    let mut legacy = json!({"kind":"paint","style":{"brush":{"tip":"round","size":2,
        "smoothing":0,"pressureSize":false},"color":"#704030"}});
    let mut points = vec![json!({"x":1.5,"y":2.5,"time":100});40_000];
    *points.last_mut().unwrap() = json!({"x":10.5,"y":2.5,"time":111});
    legacy["points"] = Value::Array(points);
    let step = Step::new("旧版上限",legacy);
    let mut limited = Playback::new(sample(),recipe(vec![step.clone()]),Colors::default(),0,false).unwrap();
    let error = limited.advance(&Context::standalone(),4096,false,false,true).unwrap_err();
    assert!(error.contains("采样点超过内存预算"),"{error}");
    assert_eq!(limited.preview().stored_tiles(),0);
    let doc = play(vec![step]);
    let line = &doc.active_layer().pixels;
    assert!(line.pixel(1,2)[3]>0 && line.pixel(10,2)[3]>0);

    let spec = StrokeSpec{brush:Brush::default(),tool:Tool::Brush,color:[0,0,0,65535],seed:1};
    for (mut op,count) in [
        (json!({"kind":"paint","style":{"brush":{"size":2},"color":"#100000"}}),40_001),
        (json!({"kind":"paint","native":spec}),MAX_SAMPLES+1),
    ] {
        op["points"] = Value::Array(vec![Value::Null;count]);
        let mut player = Playback::new(sample(),recipe(vec![Step::new("超长",op)]),Colors::default(),0,false).unwrap();
        let error = player.advance(&Context::standalone(),BUDGET,false,false,true).unwrap_err();
        assert!(error.contains("采样点数量不正确"),"{error}");
        assert_eq!(player.preview().stored_tiles(),0);
    }
}

#[test]
fn a_sparse_legacy_action_matches_an_explicit_g_pen_at_either_depth() {
    let mut sparse = json!({"kind":"paint","style":{"color":"#408020","brush":{"tip":"round"}},
        "points":[{"x":2,"y":3,"p":0.125},{"x":10,"y":6,"p":0.6},{"x":15,"y":2,"p":0.2}]});
    let mut full = sparse.clone();
    full["style"]["brush"] = json!({"tip":"round","size":14,"spacing":0.085,
        "pressureSize":true,"smoothing":0.32,"minSize":0.06});
    for depth in [Depth::Eight,Depth::Sixteen] {
        let draw = |op| run(Document::new(20,10,depth).unwrap(),recipe(vec![Step::new("合成",op)]),
            Colors::default(),BUDGET,&Context::standalone()).unwrap();
        let a = draw(sparse.clone());
        let b = draw(full.clone());
        assert!(a.stored_tiles()>0);
        for y in 0..10 {for x in 0..20 {
            assert_eq!(a.active_layer().pixels.pixel(x,y),b.active_layer().pixels.pixel(x,y));
        }}
    }
    for invalid in [json!({"size":"bad","tip":"round"}), json!({"size":1e10}), json!({})] {
        sparse["style"]["brush"] = invalid;
        assert!(run(sample(),recipe(vec![Step::new("无效",sparse.clone())]),
            Colors::default(),BUDGET,&Context::standalone()).is_err());
    }
}

#[test]
fn legacy_action_keeps_inactive_material_curves_out_of_both_depths() {
    let op = json!({
        "kind":"paint", "style":{"color":"#503c21","seed":47,
            "brush":{"tip":"round","size":24,"spacing":0.25,"hardness":0.62,
                "pressureSize":false,"smoothing":0,
                "painter":{"version":1,"enabled":false},
                "dynamics":{"velocitySize":[0,0.75,1,0.75],"pressureScatter":[0,1,1,0]}
            }},
        "points":[{"x":16.5,"y":20.5,"p":0.25,"time":100},
            {"x":22.5,"y":20.5,"p":0.75,"time":112},
            {"x":28.5,"y":20.5,"p":0.5,"time":118}]
    });
    let mut enabled = op.clone();
    enabled["style"]["brush"]["painter"]["enabled"] = json!(true);
    for depth in [Depth::Eight, Depth::Sixteen] {
        let draw = |value| run(Document::new(48,40,depth).unwrap(),
            recipe(vec![Step::new("合成曲线",value)]), Colors::default(),BUDGET,&Context::standalone()).unwrap();
        let active = draw(enabled.clone());
        for present in [true,false] {
            let mut saved = op.clone();
            if !present {
                saved["style"]["brush"].as_object_mut().unwrap().remove("painter");
            }
            let actual = draw(saved.clone());
            saved["style"]["brush"].as_object_mut().unwrap().remove("dynamics");
            let expected = draw(saved);
            assert!(actual.active_layer().pixels.pixel(16,26)[3] > 0);
            assert_eq!(active.active_layer().pixels.pixel(16,26)[3], 0);
            for y in 0..40 { for x in 0..48 {
                assert_eq!(actual.active_layer().pixels.pixel(x,y), expected.active_layer().pixels.pixel(x,y));
            }}
        }
    }
}

#[test]
fn native_smudge_actions_freeze_imported_masks_and_preserve_old_choices() {
    use mousedraw_canvas::{Editor,InkPoint};
    let source=mousedraw_brushio::legacy_parameters(&json!({
        "tip":"round","size":14,"hardness":0.6,"pressureSize":false,
        "smoothing":0,"wet":0.75,"hueJitter":70,"sizeJitter":0.28,
        "scatter":0.25,"spacing":0.125
    })).unwrap();
    let sample=[(12.5,12.5),(18.5,12.5),(23.5,14.5)];
    for depth in [Depth::Eight,Depth::Sixteen] {
        let mut base=Document::new(40,27,depth).unwrap();
        for y in 0..27 {
            for x in 0..40 {
                base.active_mut().pixels.row_mut(x,y,40)[0]=[(x*1499) as u16,825,55155,65535];
            }
        }
        let mut pictures=Vec::new();
        for neutral in [false,true] {
            let mut b=source.clone();
            b.controls.neutral_smudge=neutral;
            b.controls.match_sampler_random=neutral;
            let spec=StrokeSpec{brush:b.clone(),tool:Tool::Smudge,color:[65535;4],seed:1};
            let op=json!({"kind":"paint","native":spec,"release":true,
                "points":[{"x":12.5,"y":12.5,"us":0},{"x":18.5,"y":12.5,"us":3000},
                         {"x":23.5,"y":14.5,"us":6000}]});
            if !neutral {
                assert!(op["native"]["brush"]["controls"].get("neutral_smudge").is_none());
            }
            let actual=run(base.clone(),recipe(vec![Step::new("合成涂抹",op.clone())]),
                Colors::default(),BUDGET,&Context::standalone()).unwrap();
            if neutral {
                b.controls.neutral_smudge=false;
                b.wetness=0.;
                b.hue_jitter=0.;
            }
            let mut direct=Editor::new(base.clone());
            assert!(direct.begin(StrokeSpec{brush:b.for_precision(depth==Depth::Sixteen),..spec}));
            let p=|i:usize| InkPoint::new(sample[i].0,sample[i].1,1.,i as u64*3000);
            direct.push(p(0));
            direct.push(p(1));
            assert!(direct.end_at(p(2)));
            let mut pixels=Vec::new();
            for y in 0..27 {for x in 0..40 {
                let px=actual.active_layer().pixels.pixel(x,y);
                assert_eq!(px,direct.doc().active_layer().pixels.pixel(x,y));
                pixels.push(px);
            }}
            pictures.push(pixels);
            for field in ["match_sampler_random","neutral_smudge"] {
                let mut malformed=op.clone();
                malformed["native"]["brush"]["controls"][field]=json!([true]);
                assert!(!Step::new("损坏的控制项",malformed).available());
            }
        }
        assert_ne!(pictures[0],pictures[1]);
    }
}

#[test]
fn legacy_paint_scales_once_filters_moves_and_uses_the_true_release() {
    use mousedraw_canvas::{Editor,InkPoint};
    let raw=json!({"size":3,"tip":"round","smoothing":0.5,"spacing":0.2,
        "flow":0.51,"hardness":0.7,"pressureSize":true,"opacity":0.79,
        "advanced":{"enabled":true,
            "inputs":{"enabled":true,"pressureSmooth":0.25,"low":0.1,"high":0.92},
            "transfer":{"enabled":true,"opacity":{"source":"pressure","minimum":0.2}},
            "color":{"enabled":true,"mix":0.6}}});
    let op=json!({"kind":"paint","width":12,"height":6,
        "style":{"brush":raw,"color":"#204060","bg":"#d08010","seed":-121},
        "points":[{"x":1,"y":2,"p":0.25,"time":100},
                  {"x":5,"y":3,"p":0.75,"time":108},{"x":8.5,"y":2.5,"p":0.375,"time":118}]});
    for depth in [Depth::Eight,Depth::Sixteen] {
        let source=Document::new(24,12,depth).unwrap();
        let actual=run(source.clone(),recipe(vec![Step::new("旧动作",op.clone())]),
            Colors::default(),BUDGET,&Context::standalone()).unwrap();
        let mut pen=mousedraw_brushio::legacy_parameters(&raw).unwrap();
        pen.size=6.;
        pen.stabilization=0.;
        pen.pressure_smoothing=0.;
        pen.background=[208*257,128*257,16*257];
        let mut direct=Editor::new(source);
        assert!(direct.begin(StrokeSpec{brush:pen,tool:Tool::Brush,
            color:[32*257,64*257,96*257,65535],seed:u64::from((-121_i32) as u32)}));
        direct.push(InkPoint::new(2.,4.,0.25,1));
        // Move follows 54.5% of the displacement. Pressure retains another
        // 25% of the preceding value, while up is completely unfiltered.
        direct.push(InkPoint::new(6.36,5.09,0.454375,8001));
        assert!(direct.end_at(InkPoint::new(17.,5.,0.375,18001)));
        let pixels=&actual.active_layer().pixels;
        assert!(pixels.pixel(16,5)[3]>0);
        for y in 0..12 {for x in 0..24 {
            assert_eq!(pixels.pixel(x,y),direct.doc().active_layer().pixels.pixel(x,y),
                "legacy {depth:?} at ({x},{y})");
        }}
    }
}

#[test]
fn native_relative_clock_and_radians_preserve_classic_velocity_and_pose() {
    use mousedraw_canvas::{Editor,InkPoint};
    use mousedraw_ink::{Curve,Sampling};
    let mut brush=Brush{size:4.,sampling:Sampling::Classic,pressure_size:false,
        flow:0.61,tilt:true,hardness:0.72,spacing:0.18,..Brush::default()};
    brush.dynamics.velocity_flow=Curve(vec![[0.,0.95],[1.,0.1]]);
    let spec=StrokeSpec{brush,tool:Tool::Brush,color:[12345,23456,65432,65535],seed:43};
    let mut pts=[InkPoint::new(1.,3.,0.5,92000),InkPoint::new(8.,4.,1.,97000),
        InkPoint::new(11.,2.,0.25,101000)];
    pts[1].tilt_x=0.8712594;
    pts[2].tilt_y=-0.56342685;
    let points:Vec<_>=pts.iter().map(|p|json!({"x":p.x,"y":p.y,"p":p.pressure,
        "tiltRad":[p.tilt_x,p.tilt_y],"us":p.time_us-92000})).collect();
    let mut op=json!({"kind":"paint","native":spec,"timeOriginKnown":true,"release":true,"points":points});
    let actual=play(vec![Step::new("时钟",op.clone())]);
    let mut direct=Editor::new(sample());
    assert!(direct.begin(spec));
    direct.push(pts[0]);
    direct.push(pts[1]);
    assert!(direct.end_at(pts[2]));
    op.as_object_mut().unwrap().remove("timeOriginKnown");
    let unknown=play(vec![Step::new("无时钟",op)]);
    let mut different=false;
    for y in 0..7 {for x in 0..13 {
        let a=actual.active_layer().pixels.pixel(x,y);
        assert_eq!(a,direct.doc().active_layer().pixels.pixel(x,y));
        different|=a!=unknown.active_layer().pixels.pixel(x,y);
    }}
    assert!(different);
}

#[test]
fn native_hatches_are_disconnected_and_bad_segment_markers_do_not_play(){
    let spec=StrokeSpec{brush:Brush{size:1.5,hardness:1.,pressure_size:false,..Default::default()},
        seed:11,tool:Tool::Brush,color:[8221,138,57781,65535]};
    let mut op=json!({"kind":"paint","native":spec,"release":true,"points":[
        {"x":1.5,"y":1.5,"p":1.0,"us":1},{"x":11.5,"y":1.5,"p":1.0,"us":5000},
        {"x":1.5,"y":5.5,"p":1.0,"us":12000,"startSegment":true},
        {"x":11.5,"y":5.5,"p":1.0,"us":18000}]});
    let out=play(vec![Step::new("排线",op.clone())]);
    assert!(out.current_plane().pixel(7,1)[3]>0);
    assert!(out.current_plane().pixel(7,5)[3]>0);
    assert_eq!(out.current_plane().pixel(6,3),[0;4]);
    op["points"][3]["startSegment"]=true.into();
    assert!(run(sample(),recipe(vec![Step::new("错位",op)]),Colors::default(),BUDGET,&Context::standalone()).is_err());
}

#[test]
fn native_and_legacy_actions_preserve_glaze_over_prior_strokes() {
    let mut brush = Brush {size:4., hardness:1., pressure_size:false, opacity:0.5, ..Default::default()};
    brush.controls.deposition = Some(mousedraw_ink::Deposition { adhesion:0.5, glaze:1. });
    let spec = StrokeSpec {brush, tool:Tool::Brush, color:[255*257,0,0,65535], seed:17};
    let native = json!({"kind":"paint","native":spec,"release":true,
        "points":[{"x":5.5,"y":3.5,"p":1.},{"x":5.5,"y":3.5,"p":0.}]});
    let legacy = json!({"kind":"paint","style":{"color":"#00ff00","brush":{
        "tip":"round","size":4,"opacity":0.5,"pressureSize":false,"smoothing":0,
        "painter":{"version":1,"enabled":true,"adhesion":0.5,"glaze":1.}
    }},"points":[{"x":5.5,"y":3.5,"p":1.},{"x":5.5,"y":3.5,"p":0.}]});
    for (first, second, color) in [
        (native.clone(), legacy.clone(), [65535,0,0,32768]),
        (legacy, native, [0,65535,0,32768])
    ] {
        let mut book=Book::default();
        book.selected_mut().unwrap().steps=vec![Step::new("底色",first),Step::new("薄涂",second)];
        let saved=Book::read(&book.encode().unwrap(),false).unwrap();
        let result=play(saved.selected().unwrap().steps.clone());
        assert_eq!(result.current_plane().pixel(5,3), color);
    }
}

#[test]
fn action_paint_rejects_hidden_planes_and_limits_stationary_spray() {
    for v in [
        json!({"style":{"brush":{"size":2,"tip":"round","dualSample":"hidden"}}}),
        json!({"style":{"brush":{"size":2,"sequence":{"images":["hidden"]}}}}),
        json!({"style":{"brush":{"size":2,"path":"synthetic.png"}}}),
        json!({"native":{"brush":{"controls":{"closed_fill":"true"}}}}),
        json!({"native":{"brush":{"controls":{"deposition":{"glaze":1.1}}}}}),
        json!({"native":{"brush":{"controls":{"deposition":{"adhesion":-0.1}}}}}),
        json!({"native":{"brush":{"controls":{"deposition":[0,0.5]}}}}),
        json!({"native":{"brush":{"controls":{"deposition":{"glaze":[]}}}}}),
        json!({"native":{"brush":[]}}),json!({"native":{"brush":{"dual":[]}}}),
        json!({"native":{"brush":{"sequence":{"tips":[{}]}}}}),
        json!({"native":{"brush":{"controls":{"opacity":[{},{},{},{}]}}}}),
    ] {
        let mut op=v;
        op["kind"]=json!("paint");
        let mut step=Step::new("不可回放",op);
        assert!(!step.available());
        step.enabled=true;
        assert!(run(sample(),recipe(vec![step]),Colors::default(),BUDGET,&Context::standalone()).is_err());
    }
    let spec=StrokeSpec{brush:Brush{size:3000.,airbrush_hz:240.,..Brush::default()},
        tool:Tool::Brush,color:[0,0,0,65535],seed:1};
    let op=json!({"kind":"paint","native":spec,"points":[{"x":5,"y":4,"us":0},{"x":5,"y":4,"us":500000}]});
    let mut player=Playback::new(sample(),recipe(vec![Step::new("定时喷涂",op)]),Colors::default(),0,false).unwrap();
    let message=player.advance(&Context::standalone(),BUDGET,false,false,true).unwrap_err();
    assert!(message.contains("累计绘制量"),"{message}");
    assert_eq!(player.preview().stored_tiles(),0);
}

#[test]
fn native_samples_are_deterministic_and_have_no_embedded_resources(){
    let spec=StrokeSpec{brush:Brush{size:3.,pressure_size:false,..Brush::default()},tool:Tool::Brush,color:[400,12123,900,65535],seed:4};
    let op=json!({"kind":"paint","native":spec,"points":[{"x":2,"y":3,"p":1},{"x":10,"y":3,"p":1}]});
    let d=play(vec![Step::new("笔画",op.clone())]);
    assert!(d.active_layer().pixels.pixel(4,3)[3]>0);
    let next=play(vec![Step::new("笔画",op)]);
    assert_eq!(next.active_layer().pixels.pixel(6,3),d.active_layer().pixels.pixel(6,3));
}

#[test]
fn independently_spaced_masks_round_trip_as_a_native_action_and_match_the_legacy_recipe() {
    use mousedraw_canvas::{Editor, InkPoint};
    let raw=json!({"tip":"round","size":8,"flow":0.5,"spacing":0.5,"smoothing":0.,
        "pressureSize":false,"advanced":{"enabled":true,"dual":{"enabled":true,"tip":"round",
        "size":1.,"hardness":1.,"spacing":0.25,"scatter":0.,"press":false,"flow":0.25}}});
    let points=json!([{"x":3.5,"y":3.5,"us":0},{"x":5.5,"y":3.5,"us":3000}]);
    let legacy=json!({"kind":"paint","style":{"brush":raw,"color":"#204060","seed":13},
        "points":points});
    let brush=mousedraw_brushio::legacy_parameters(&raw).unwrap();
    let spec=StrokeSpec{brush,tool:Tool::Brush,color:[32*257,64*257,96*257,65535],seed:13};
    let op=json!({"kind":"paint","native":spec,"release":true,"points":points});
    let mut book=Book::default();
    book.selected_mut().unwrap().steps=vec![Step::new("双重笔尖",op.clone())];
    let restored=Book::read(&book.encode().unwrap(),false).unwrap();
    let step=restored.selected().unwrap().steps[0].clone();
    assert!(step.available() && step.enabled);
    for depth in [Depth::Eight, Depth::Sixteen] {
        let source=Document::new(13,7,depth).unwrap();
        let mut direct=Editor::new(source.clone());
        assert!(direct.begin(spec.clone()));
        direct.push(InkPoint::new(3.5,3.5,1.,0));
        assert!(direct.end_at(InkPoint::new(5.5,3.5,1.,3000)));
        for item in [step.clone(),Step::new("旧双重笔尖",legacy.clone())] {
            let actual=run(source.clone(),recipe(vec![item]),Colors::default(),BUDGET,
                &Context::standalone()).unwrap();
            for y in 0..7 {for x in 0..13 {
                assert_eq!(actual.active_layer().pixels.pixel(x,y),
                    direct.doc().active_layer().pixels.pixel(x,y),"{depth:?} ({x}, {y})");
            }}
            if depth == Depth::Sixteen {assert_eq!(actual.active_layer().pixels.pixel(4,3)[3],14336);}
        }
    }
    // A saved native packet from before this field was introduced keeps
    // the original single-contact paired head, even on a modern receiver.
    let mut old=op;
    old["native"]["brush"]["dual"].as_object_mut().unwrap().remove("independent");
    let unchanged=play(vec![Step::new("旧双头",old)]);
    assert_eq!(unchanged.active_layer().pixels.pixel(4,3)[3],32768);
}

#[test]
fn independent_mask_cannot_bypass_action_limits_with_a_small_primary_or_nested_arrays() {
    use mousedraw_ink::{DualStroke,DualTip};
    let brush=Brush {size:100.,airbrush_hz:240.,
        dual:Some(DualTip {scale:5.,independent:Some(DualStroke {count:12,..Default::default()}),
            ..Default::default()}),..Default::default()};
    let spec=StrokeSpec{brush,tool:Tool::Brush,color:[0,0,0,65535],seed:1};
    let op=json!({"kind":"paint","native":spec,"points":[{"x":5,"y":4,"us":0},{"x":5,"y":4,"us":500000}]});
    let mut player=Playback::new(sample(),recipe(vec![Step::new("副笔尖预算",op.clone())]),Colors::default(),0,false).unwrap();
    let message=player.advance(&Context::standalone(),BUDGET,false,false,true).unwrap_err();
    assert!(message.contains("累计绘制量"),"{message}");
    assert_eq!(player.preview().stored_tiles(),0);
    for invalid in [json!({"curve":[]}), json!(vec![[0,1];129])] {
        let mut bad = op.clone();
        bad["native"]["brush"]["controls"]["head_profile"] = invalid;
        assert!(!Step::new("无效笔尖曲线",bad).available());
    }
    for d in [json!([]),json!({"amount":[{},{},{},{}]}),json!({"diameter":[[]]}),
        json!({"spread":[{"curve":vec![[0,1];129]}]})] {
        let mut bad=op.clone();
        bad["native"]["brush"]["dual"]["independent"]=d;
        assert!(!Step::new("无效副笔尖",bad).available());
    }
}

#[test]
fn native_programs_record_only_the_recipe_and_match_both_heads_of_an_imported_action() {
    let raw=json!({"tip":"chalk","size":9,"flow":0.55,"spacing":0.4,"smoothing":0.,
        "pressureSize":false,"advanced":{"enabled":true,
        "shape":{"enabled":true,"flipY":true},
        "dual":{"enabled":true,"tip":"pastel","size":1.25,"spacing":0.25,
            "count":2,"scatter":0.25,"flip":true,"flow":0.6}}});
    let points=json!([{"x":2.5,"y":3.5,"us":0},{"x":10.5,"y":3.5,"us":6000}]);
    let legacy=json!({"kind":"paint","style":{"brush":raw,"color":"#204060","seed":117},
        "points":points});
    let mut b=mousedraw_brushio::legacy_parameters(&raw).unwrap();
    assert!(b.has_procedural() && b.procedural_bytes()>0);
    b.prepare_procedural();
    let spec=StrokeSpec{brush:b,tool:Tool::Brush,color:[32*257,64*257,96*257,65535],seed:117};
    let op=json!({"kind":"paint","native":spec,"release":true,"points":points});
    let brush=&op["native"]["brush"];
    assert!(brush["tip"].is_null() && brush["dual"]["tip"].is_null());
    assert!(!op.to_string().contains("coverage"));
    let mut book=Book::default();
    book.selected_mut().unwrap().steps=vec![Step::new("粉笔与粉彩",op)];
    let saved=Book::read(&book.encode().unwrap(),false).unwrap();
    let item=saved.selected().unwrap().steps[0].clone();
    for depth in [Depth::Eight,Depth::Sixteen] {
        let run_step=|step| run(Document::new(13,7,depth).unwrap(),recipe(vec![step]),
            Colors::default(),BUDGET,&Context::standalone()).unwrap();
        let a=run_step(Step::new("旧格式",legacy.clone()));
        let b=run_step(item.clone());
        let mut positive=0;
        for y in 0..7 { for x in 0..13 {
            let pixel=a.active_layer().pixels.pixel(x,y);
            if pixel[3]>0 { positive+=1; }
            assert_eq!(pixel,b.active_layer().pixels.pixel(x,y),"{depth:?} at ({x},{y})");
        }}
        assert!(positive>12);
    }
}
#[test]
fn atn_roundtrip_rejects_truncation_and_unsupported_exports(){
    let mut set=Set::new("示例 🎨");
    set.items.push(recipe(vec![cmd("duplicate"),cmd("stamp"),Step::new("暂停",json!({"kind":"stop","text":"检查","resume":true}))]));
    let bytes=atn::write(&set).unwrap();
    let book=Book::read(&bytes,true).unwrap();
    assert_eq!(book.current().name,"示例 🎨");
    let steps=&book.selected().unwrap().steps;
    assert_eq!(steps[0].op["id"],"duplicate");
    assert_eq!(steps[1].op["id"],"stamp");
    assert_eq!(steps[2].op["text"],"检查");
    for len in 0..bytes.len(){assert!(Book::read(&bytes[..len],true).is_err());}
    set.items[0].steps.push(fill());
    assert!(atn::write(&set).is_err());
}
#[test]
fn batch_sanitizes_names_skips_errors_and_never_overwrites(){
    let folder=tempfile::tempdir().unwrap();
    let path=folder.path().join("outputs.zip");
    let ctx=Context::standalone();
    let options=BatchOptions{prefix:"../前缀/".into(),..Default::default()};
    let batch=Batch{inputs:vec![Item::Current("A.png".into(),Box::new(sample())),
        Item::File(folder.path().join("missing.png")),Item::Current("a.png".into(),Box::new(sample()))],
        recipe:recipe(vec![fill()]),colors:Colors::default(),options};
    let report=batch.write(&path,BUDGET,&ctx,|_|{}).unwrap();
    assert_eq!(report.succeeded,2);
    assert!(report.records[1].error.is_some());
    let mut zip=zip::ZipArchive::new(File::open(&path).unwrap()).unwrap();
    assert_eq!(zip.len(),3);
    assert!(zip.file_names().all(|s|!s.contains(['\\','/'])));
    assert_eq!(zip.file_names().map(str::to_lowercase).collect::<std::collections::HashSet<_>>().len(),3);
    let mut report=String::new();
    zip.by_name("批处理记录.json").unwrap().read_to_string(&mut report).unwrap();
    assert!(!report.contains(&folder.path().to_string_lossy().to_string()));
    drop(zip);
    let before=std::fs::read(&path).unwrap();
    assert!(batch.write(&path,BUDGET,&ctx,|_|{}).is_err());
    assert_eq!(std::fs::read(path).unwrap(),before);
}
#[test]
fn failed_batch_leaves_no_partial_archive_or_staging_files(){
    let folder=tempfile::tempdir().unwrap();
    let path=folder.path().join("outputs.zip");
    let ctx=Context::standalone();
    let batch=Batch{inputs:vec![Item::Current("图像".into(),Box::new(sample()))],
        recipe:recipe(vec![fill()]),colors:Colors::default(),options:BatchOptions{limit:1,..Default::default()}};
    assert!(batch.write(&path,BUDGET,&ctx,|_|{}).is_err());
    assert!(!path.exists());
    assert_eq!(folder.path().read_dir().unwrap().count(),0);
}

#[test]
fn selection_parameters_and_layer_mask_save_preserve_fractional_edges(){
    let ctx=Context::standalone();
    let steps=vec![
        Step::new("矩形",json!({"kind":"region","mode":"replace","shape":"rect","radius":2.5,"antialias":true,
            "points":[{"x":1.25,"y":0.25},{"x":11.75,"y":6.75}]})),
        Step::new("变换",json!({"kind":"moveSelection","centered":true,"x":0,"y":0,"sx":0.72,"sy":1.0,"angle":10})),
        Step::new("存储",json!({"kind":"saveSelection","layerMask":true,"mode":"replace"})),
    ];
    let doc=play(steps);
    let selected=doc.selection.as_ref().unwrap();
    assert!(selected.value(6,3)>53000&&selected.value(0,0)==0);
    assert!((0..7).any(|y|(0..13).any(|x|selected.value(x,y)%257!=0)));
    let mut other=doc.clone();
    other.selection=None;
    let load=Step::new("载入",json!({"kind":"selection","source":"mask","mode":"replace","associated":true,"component":3}));
    let got=run(other,recipe(vec![load]),Colors::default(),BUDGET,&ctx).unwrap().selection.unwrap();
    for y in 0..7{for x in 0..13{assert_eq!(selected.value(x,y),got.value(x,y));}}
    let absent=Step::new("存储",json!({"kind":"saveSelection","name":"无此通道","replace":true,"unique":true}));
    assert!(run(doc,recipe(vec![absent]),Colors::default(),BUDGET,&ctx).is_err());
}

#[test]
fn editable_adjustment_updates_preserve_existing_mask_and_require_the_right_layer(){
    let ctx=Context::standalone();
    let model=mousedraw_tone::Adjustment::new(78,[0;3],[255;3]).unwrap();
    let mut value=json!({"kind":"tone","output":"adjustment","native":model,"selection":true,"opacity":0.75,"name":"测试色阶"});
    let mut doc=sample();
    doc.selection=Some(Selection::rectangle(doc.dimensions(),[1,1],[9,6]));
    let created=run(doc,recipe(vec![Step::new("新建",value.clone())]),Colors::default(),BUDGET,&ctx).unwrap();
    let old=created.active_layer().mask.clone().unwrap();
    value["edit"]=true.into();
    value["opacity"]=json!(0.5);
    value["native"]["values"][1]=json!(1.25);
    let op=Step::new("修改",value);
    assert!(run(sample(),recipe(vec![op.clone()]),Colors::default(),BUDGET,&ctx).is_err());
    let changed=run(created,recipe(vec![op]),Colors::default(),BUDGET,&ctx).unwrap();
    assert_eq!(changed.layers.len(),2);
    assert_eq!(changed.active_layer().opacity,32768);
    assert!(changed.active_layer().mask.as_ref().unwrap().same(&old));
}

#[test]
fn relative_warp_rejects_damaged_mesh_and_wrong_plane(){
    let ctx=Context::standalone();
    let valid=json!({"kind":"matrix","method":"pixel","bounds":[0,0,26,14],
        "mesh":{"columns":1,"rows":1,"points":[[2,0],[28,0],[2,14],[28,14]]},"targetMask":false});
    let doc=play(vec![fill(),Step::new("网格",valid.clone())]);
    assert_eq!(doc.active_layer().pixels.pixel(0,3)[3],0);
    assert_eq!(doc.active_layer().pixels.pixel(1,3),[1001,12345,65432,65535]);
    for index in 0..3{
        let mut bad=valid.clone();
        match index{
            0=>bad["mesh"]["columns"]=129.into(),
            1=>bad["mesh"]["points"]=json!([[2,0],[28,0],[2,14]]),
            _=>bad["targetMask"]=true.into(),
        }
        assert!(run(doc.clone(),recipe(vec![Step::new("错误网格",bad)]),Colors::default(),BUDGET,&ctx).is_err());
    }
}

#[test]
fn content_scale_replays_relative_to_each_source_and_checks_channel_and_marks(){
    use mousedraw_edits::{seams,Work};
    let doc=play(vec![fill()]);
    let ctx=Context::standalone();
    let setup=seams::inspect(&doc,&Work::new(&ctx,BUDGET)).unwrap();
    let mut q=setup.start();
    q.amount=0.;
    q.kernel=mousedraw_edits::geometry::Kernel::Nearest;
    q.target.w=8.;
    q.guard.add(seams::Mark{pen:seams::Pen::Protect,size:3.,opacity:0.8,
        points:vec![seams::Dot{point:[4.,3.],pressure:0.65}]}).unwrap();
    let step=|q:&seams::State|Step::new("缩放",json!({"kind":"scaleContent","settings":q,"targetMask":false}));
    let res=run(doc.clone(),recipe(vec![step(&q)]),Colors::default(),BUDGET,&ctx).unwrap();
    assert_eq!(res.active_layer().pixels.pixel(2,3),[1001,12345,65432,65535]);
    assert_eq!(res.active_layer().pixels.pixel(10,3)[3],0);
    assert_eq!(doc.active_layer().pixels.pixel(10,3)[3],65535);
    let larger=run(Document::new(26,14,Depth::Sixteen).unwrap(),recipe(vec![fill(),step(&q)]),Colors::default(),BUDGET,&ctx).unwrap();
    assert_eq!(larger.active_layer().pixels.pixel(14,3)[3],65535);
    assert_eq!(larger.active_layer().pixels.pixel(17,3)[3],0);
    q.guard.source=seams::Guard::Channel(0);
    assert!(run(doc.clone(),recipe(vec![step(&q)]),Colors::default(),BUDGET,&ctx).is_err());
    q.guard.source=seams::Guard::None;
    Arc::make_mut(&mut q.guard.marks[0]).points[0].pressure=1.2;
    assert!(run(doc,recipe(vec![step(&q)]),Colors::default(),BUDGET,&ctx).is_err());
}

mod images;

#[test]
fn legacy_closed_fill_charges_the_interior_and_ignores_pen_diameter_and_pressure() {
    let command = json!({"kind":"paint","style":{"color":"#204060","brush":{
        "size":1,"tip":"round","smoothing":0.,"opacity":0.79,"flow":0.5,
        "pressureSize":true,"pressureOpacity":true,"painter":{"enabled":true,"fill":true}}},
        "points":[{"x":1,"y":1,"p":0.05},{"x":11,"y":1,"p":1},
                 {"x":11,"y":6,"p":0.12},{"x":1,"y":6,"p":0.}]});
    let step = Step::new("涂色",command.clone());
    assert!(step.available());
    let result = play(vec![step]);
    let a = result.active_layer().pixels.pixel(6,3);
    assert_eq!(&a[..3],&[32*257,64*257,96*257]);
    assert!(a[3].abs_diff(25886)<=2,"{a:?}");
    assert_eq!(result.active_layer().pixels.pixel(0,3),[0;4]);

    let mut large = command;
    large["points"] = json!([{"x":2,"y":2},{"x":4093,"y":2},{"x":4093,"y":4093},{"x":2,"y":4093}]);
    let empty = Document::new(4096,4096,Depth::Eight).unwrap();
    let mut p = Playback::new(empty,recipe(vec![Step::new("超限",large)]),Colors::default(),0,false).unwrap();
    let msg = p.advance(&Context::standalone(),8*1024*1024,false,false,true).unwrap_err();
    assert!(msg.contains("闭合涂色"),"{msg}");
    assert_eq!(p.preview().stored_tiles(),0);
}

#[test]
fn mask_playback_keeps_fractional_feather_density_and_disabled_state_on_inversion(){
    let op = |value| Step::new("蒙版控制", json!({"kind":"layer","patch":{
        "maskFeather":value,"maskDensity":0.375,"maskEnabled":false
    }}));
    let d=play(vec![cmd("maskAdd"),op(2.25),cmd("maskInvert")]);
    let l=d.active_layer();
    assert_eq!(l.mask_feather(),2.25);
    assert_eq!(l.mask_density,24576);
    assert_eq!(l.mask_default,0);
    assert!(!l.mask_enabled);
    for steps in [vec![op(2.25)],vec![cmd("maskAdd"),op(512.01)],vec![cmd("maskAdd"),op(-1.)]]{
        assert!(run(sample(),recipe(steps),Colors::default(),BUDGET,&Context::standalone()).is_err());
    }
}
