use super::*;
use mousedraw_canvas::{Editor, InkPoint};
use mousedraw_ink::{Curve, DualTip, Texture, TipSequence};
use serde_json::Value;

fn pictured() -> Brush {
    let tip = Texture::new(3, 2, vec![0, 17843, 45555, 62222, 42147, 65535]).unwrap();
    let color = Texture::colored(2, 2,
        vec![[5000,3200,5540,62001], [22011,9120,11,52300], [451,65535,249,62000], [0;4]]).unwrap();
    let mut brush = Brush {
        size: 6., flow: 0.7, spacing: 0.23,
        tip: Some(tip.clone()),
        dual: Some(DualTip { tip: Some(Texture::new(2, 1, vec![31415, 62565]).unwrap()),
            strength: 0.57, ..Default::default() }),
        texture: Some(Texture::new(2, 2, vec![100, 64431, 65110, 43444]).unwrap()),
        texture_strength: 0.43,
        sequence: Some(TipSequence { tips: vec![color.clone(), tip, color], ..Default::default() }),
        ..Default::default()
    };
    brush.controls.head_profile = Curve(vec![[0.,0.],[0.6,0.41],[1.,0.96]]);
    brush.normalized()
}

fn recorded(b: &Brush) -> (StrokeSpec, Value) {
    let spec = StrokeSpec {
        brush: b.clone(), tool: Tool::Brush, color: [1243,13597,27731,61947], seed: 51,
    };
    let local = references(b, &Context::standalone()).unwrap().unwrap();
    let style = StrokeSpec { brush: b.style_only(), ..spec.clone() };
    (spec, json!({"kind":"paintLocal","native":style,"localImages":local,"release":true,
        "points":[{"x":2.25,"y":2.5,"p":0.95,"us":0},{"x":10.75,"y":3.5,"p":0.8,"us":7400}]}))
}

#[test]
fn local_ink_reopens_without_embedded_images_and_renders_identically_at_both_depths() {
    assert_replays(pictured());
}

#[test]
fn pigment_actions_preserve_source_references_and_reject_invalid_modes() {
    use mousedraw_ink::{blend::Blend,Pigment};
    let mut b = pictured();
    let (_, old) = recorded(&b);
    assert!(old["native"]["brush"]["controls"].get("pigment").is_none());
    b.controls.pigment = Some(Pigment {
        mode: Blend::Multiply, strength:0.42, suggestion:Some(Blend::ColorBurn)
    });
    let (_, current) = recorded(&b);
    assert_eq!(old["localImages"],current["localImages"]);
    assert_replays(b);
    for bad in [json!(null),json!(1),json!({"mode":"Dissolve","strength":0.5}),
        json!({"mode":"Normal","strength":1.01}),json!({"mode":"Add","strength":-0.5}),
        json!({"mode":"Add","strength":0.5,"suggestion":"Color"}),
        json!({"mode":"Multiply","file":"x","strength":1}),
        json!({"mode":"Unknown","strength":1}),json!({"mode":"Hue"})] {
        let mut op = current.clone();
        op["native"]["brush"]["controls"]["pigment"] = bad;
        assert!(!Step::new("颜料混合参数损坏",op).available());
    }
}

#[test]
fn contact_wash_is_an_optional_strict_action_flag() {
    let mut b = pictured();
    b.wetness = 0.66;
    b.hue_jitter = 0.91;
    let (_, old) = recorded(&b);
    assert!(old["native"]["brush"]["controls"].get("contact_wash").is_none());
    b.controls.contact_wash = true;
    let (_, current) = recorded(&b);
    assert_eq!(old["localImages"],current["localImages"]);
    assert_replays(b);
    for bad in [json!(null),json!(1),json!([true]),json!("true")] {
        let mut op = current.clone();
        op["native"]["brush"]["controls"]["contact_wash"] = bad;
        assert!(!Step::new("逐印湿色参数损坏",op).available());
    }
}

#[test]
fn stored_colour_rolls_replay_with_and_without_each_channel() {
    let mut b = pictured();
    b.saturation_jitter = 0.18;
    b.value_jitter = 0.08;
    let (_, old) = recorded(&b);
    assert!(old["native"]["brush"]["controls"].get("pigment_jitter").is_none());
    for scales in [[0.35,0.22],[0.,0.22],[0.35,0.]] {
        b.controls.pigment_jitter = scales;
        let (_, current) = recorded(&b);
        assert_eq!(old["localImages"],current["localImages"]);
        assert_replays(b.clone());
    }
    for bad in [json!(null),json!([0]),json!([0,0,0]),json!([0,true]),
        json!([-0.1,0.5]),json!([1.1,0.5]),json!("x")] {
        let mut op = old.clone();
        op["native"]["brush"]["controls"]["pigment_jitter"] = bad;
        assert!(!Step::new("颜色抖动参数损坏",op).available());
    }
}

#[test]
fn local_ink_restores_per_contact_mirrors_without_changing_source_references() {
    let mut b = pictured();
    let (_, old) = recorded(&b);
    assert!(old["native"]["brush"]["controls"].get("mirror_jitter").is_none());
    b.controls.mirror_jitter = [true,true];
    let (_, current) = recorded(&b);
    assert_eq!(old["localImages"],current["localImages"]);
    for bad in [json!(null),json!([true]),json!([false,true,false]),json!([false,1]),json!("x")] {
        let mut op = current.clone();
        op["native"]["brush"]["controls"]["mirror_jitter"] = bad;
        assert!(!Step::new("镜像参数损坏",op).available());
    }
    assert_replays(b);
}

#[test]
fn smudge_action_preserves_independent_flow_and_old_effective_strength() {
    let operation = |strength, flow| {
        let mut brush = Brush {
            size: 32., pressure_size: false, spacing: 1. / 32., smudge_strength: strength,
            ..Brush::studio_default(Tool::Smudge)
        };
        brush.set_smudge_flow(flow);
        let spec = StrokeSpec { brush, tool: Tool::Smudge, color: [65535;4], seed: 41 };
        json!({"kind":"paint","native":spec,"release":true,
            "points":[{"x":5.5,"y":3.5,"p":1.,"us":0},{"x":8.5,"y":3.5,"p":1.,"us":4200}]})
    };
    let current = operation(0.5,0.5);
    let old = operation(0.25,1.);
    assert!(old["native"]["brush"]["controls"].get("smudge_flow").is_none());
    for bad in [json!(-0.1),json!(1.1),json!([]),json!(true),json!("0.5")] {
        let mut changed = current.clone();
        changed["native"]["brush"]["controls"]["smudge_flow"] = bad;
        assert!(!Step::new("无效涂抹流量",changed).available());
    }
    for depth in [Depth::Eight, Depth::Sixteen] {
        let mut doc = Document::new(13,7,depth).unwrap();
        for y in 0..7 {
            let row = doc.active_mut().pixels.row_mut(0,y,13);
            row[..6].fill([65535,0,0,65535]);
            row[6..13].fill([0,65535,0,65535]);
        }
        let play = |op| {
            let action = recipe(vec![Step::new("涂抹",op)]);
            engine::run(doc.clone(),action,Colors::default(),BUDGET,&Context::standalone()).unwrap()
        };
        let a = play(current.clone());
        let b = play(old.clone());
        assert!(a.current_plane().pixel(8,3)[0]>0);
        for y in 0..7 { for x in 0..13 {
            assert_eq!(a.current_plane().pixel(x,y),b.current_plane().pixel(x,y));
        }}
    }
}

#[test]
fn ribbon_replays_from_local_frames_and_rejects_an_ambiguous_sequence() {
    let mut b = pictured();
    b.controls.ribbon = Some(mousedraw_ink::Ribbon {
        flip_y: true, aspect: vec![1.25, 0.75, 1.25], scale: 0.63, ..Default::default()
    });
    let (_, mut op) = recorded(&b);
    assert!(Step::new("丝带",op.clone()).available());
    let key = op["localImages"]["texture"].clone();
    op["localImages"] = json!({"texture":key});
    assert!(!Step::new("缺少笔尖",op).available());
    for invalid in [json!([]),json!({"aspect":vec![0.3;25]}),json!({"aspect":[0.]}),
        json!({"stable_width":1})] {
        let (_, mut op) = recorded(&b);
        op["native"]["brush"]["controls"]["ribbon"] = invalid;
        assert!(!Step::new("无效丝带",op).available());
    }
    assert_replays(b.clone());
    b.controls.ribbon.as_mut().unwrap().stable_width = true;
    b.size_jitter = 0.61;
    b.flow_jitter = 0.24;
    b.fixed_tilt_x = Some(b.max_tilt);
    b.projection = true;
    assert_replays(b);
}

#[test]
fn stroke_paper_coordinates_survive_local_recipe_replay() {
    let mut b = pictured();
    b.paper=Some(Default::default());
    b.controls.paper_motion=Some(mousedraw_ink::PaperMotion{
        mapping:mousedraw_ink::PaperMapping::Warp,relative:true,phase:0.33,
        scale:0.05,offset:0.7,angle:0.14,
    });
    b.controls.paper_surface=Some(mousedraw_ink::PaperSurface{softness:0.35,structure:0.18,invert:true});
    b.controls.paper_gradation=Some(0.51);
    b.tilt=true;
    b.fixed_tilt_x=Some(0.64);
    assert!(b.tilted_paper());
    for invalid in [json!(-0.3),json!(2.1),json!([0.5])] {
        let (_,mut op)=recorded(&b);
        op["native"]["brush"]["controls"]["paper_gradation"]=invalid;
        assert!(!Step::new("无效倾斜渐变",op).available());
    }
    assert!(b.moving_paper() && b.prepared_paper_required());
    for invalid in [json!("filter"),json!({"softness":1.2}),json!({"structure":-0.4}),json!({"invert":1})] {
        let (_,mut op)=recorded(&b);
        op["native"]["brush"]["controls"]["paper_surface"]=invalid;
        assert!(!Step::new("无效纸纹",op).available());
    }
    for invalid in [json!([]),json!({"mapping":"unknown"}),json!({"scale":-0.4}),json!({"relative":1})] {
        let (_,mut op)=recorded(&b);
        op["native"]["brush"]["controls"]["paper_motion"]=invalid;
        assert!(!Step::new("无效纸纹",op).available());
    }
    assert_replays(b);
}

#[test]
fn a_paper_recipe_uses_only_the_selected_local_source() {
    use mousedraw_ink::{PaperKind, PaperRecipe, PaperBlend};
    let mut b = pictured();
    b.controls.paper_recipe = Some(PaperRecipe {
        source: Some(PaperKind::Metal), mode: PaperBlend::Light, noise: 0.1,
        profile: Curve(vec![[0.,0.2],[0.45,0.57],[1.,0.95]]),
        per_tip: true, flip_y: true,
        depth: vec![mousedraw_ink::Driver { source: mousedraw_ink::InputSource::Pressure,
            minimum: 0.11, ..Default::default() }],
        ..Default::default()
    });
    let (_, op) = recorded(&b);
    assert!(op["localImages"].get("texture").is_none());
    let mut only = b.clone();
    only.tip = None;
    only.dual = None;
    only.sequence = None;
    assert!(references(&only,&Context::standalone()).unwrap().is_none());
    for value in [json!([]), json!({"source":"unknown"}), json!({"source":"Rock","noise":3.}),
        json!({"source":"Fibre","profile":vec![[0.,1.];129]}),json!({"mode":"Light"}),
        json!({"source":"Fibre","file":"bad"}), json!({"source":"Rock","profile":[[-1,1]]}),
        json!({"source":"TipNoise","depth":[{},{},{},{}]}),
        json!({"source":"TipNoise","depth":[{"curve":vec![[0.,1.];129]}]}),
        json!({"source":"Paper","per_tip":"yes"}),json!({"source":"Rock","after_stroke":1})]
    {
        let mut invalid = op.clone();
        invalid["native"]["brush"]["controls"]["paper_recipe"] = value;
        assert!(!Step::new("纸面参数无效", invalid).available());
    }
    assert_replays(b.clone());
    b.controls.paper_recipe.as_mut().unwrap().source = None;
    assert!(recorded(&b).1["localImages"]["texture"].is_string());
    assert_replays(b.clone());
    let p = b.controls.paper_recipe.as_mut().unwrap();
    p.per_tip = false;
    p.after_stroke = true;
    b.dynamics.texture = Curve(vec![[0.,0.],[1.,0.7]]);
    assert_replays(b);
}

#[test]
fn wet_boundaries_replay_with_local_images_and_validate_named_properties() {
    for width in [0.01, 0.12, 0.45] {
        let mut b = pictured();
        b.controls.wet_edges = Some(mousedraw_ink::WetEdges { strength: 0.6, width });
        b.controls.deposition = Some(mousedraw_ink::Deposition { adhesion: 0.03, glaze: 0.75 });
        assert!(b.has_wet_edges(Tool::Brush));
        for bad in [json!([0.6,0.2]), json!({"strength":1.2}), json!({"width":0.}),
            json!({"width":0.46}), json!({"strength":true}), json!({"radius":12})]
        {
            let (_, mut data) = recorded(&b);
            data["native"]["brush"]["controls"]["wet_edges"] = bad;
            assert!(!Step::new("湿边参数越界",data).available());
        }
        assert_replays(b);
    }
}

fn assert_replays(b: Brush) {
    let (spec, op) = recorded(&b);
    let ids = &op["localImages"];
    assert_eq!(ids["frames"][0], ids["frames"][2]);
    assert_eq!(ids["frames"][1], ids["tip"]);
    assert_ne!(ids["texture"], ids["second"]);
    let mut book = Book::default();
    book.selected_mut().unwrap().steps = vec![Step::new("本机笔刷", op)];
    let bytes = book.encode().unwrap();
    let text = std::str::from_utf8(&bytes).unwrap();
    for private in ["coverage","\"rgb\":","\"path\":","file://","\"filename\":"] {
        assert!(!text.contains(private),"{private}");
    }
    let loaded = Book::read(&bytes,true).unwrap();
    let action = loaded.selected().unwrap().clone();
    assert!(LocalImages::needs(&action));
    let mut sources = LocalImages::default();
    // Simulate a fresh import; Arc identity and preset identifiers must not matter.
    sources.add_brush(&pictured());
    let ctx = Context::standalone();
    for depth in [Depth::Eight, Depth::Sixteen] {
        let mut doc = Document::new(13,7,depth).unwrap();
        if b.controls.pigment.is_some() {
            // A transparent surface cannot detect a discarded blend mode.
            for y in 0..7 {
                doc.active_mut().pixels.row_mut(0,y,13).fill([9252,15211,24672,40863]);
            }
        }
        let mut e = Editor::new(doc.clone());
        assert!(e.begin(spec.clone()));
        e.push_into(InkPoint::new(2.25,2.5,0.95,0),&mut Vec::new());
        e.end_at(InkPoint::new(10.75,3.5,0.8,7400));
        assert!(e.doc().stored_tiles()>0);
        let result = engine::run_with_images(doc,action.clone(),Colors::default(),BUDGET,&ctx,&mut sources).unwrap();
        for y in 0..7 { for x in 0..13 {
            assert_eq!(result.active_layer().pixels.pixel(x,y),e.doc().active_layer().pixels.pixel(x,y),
                "{depth:?} {x} {y}");
        }}
    }
}

#[test]
fn missing_changed_or_incomplete_images_stop_before_painting() {
    let b = pictured();
    let (_, op) = recorded(&b);
    for i in 0..5 {
        let mut from_disk = pictured();
        match i {
            0 => from_disk = Brush::default(),
            1 => from_disk.texture = Some(Texture::new(2,2,vec![101,64431,65110,43444]).unwrap()),
            2 => from_disk.dual = None,
            3 => from_disk.sequence = None,
            _ => {
                from_disk.tip = None;
                from_disk.sequence.as_mut().unwrap().tips.remove(1);
            }
        }
        let mut bank = LocalImages::default();
        bank.add_brush(&from_disk);
        let action = recipe(vec![Step::new("本机",op.clone())]);
        let mut p = Playback::new(sample(),action,Colors::default(),0,false).unwrap();
        p.set_images(bank);
        let msg = p.advance(&Context::standalone(),BUDGET,false,false,true).unwrap_err();
        assert!(msg.contains("原笔刷"),"{msg}");
        assert_eq!(p.preview().stored_tiles(),0);
    }
}

#[test]
fn external_paint_rejects_embedded_planes_invalid_ids_and_ambiguous_fallbacks() {
    let (_, valid) = recorded(&pictured());
    let hash = "ab".repeat(32);
    for bad in [json!({}), json!([]), json!({"path":"unused"}), json!({"tip":"some.png"}),
        json!({"tip":"AB".repeat(32)}), json!({"frames":[]}), json!({"frames":vec![hash;25]}),
        json!({"second":{"coverage":[11]}}), Value::Null] {
        let mut op = valid.clone();
        op["localImages"] = bad;
        assert!(!Step::new("异常引用",op).available());
    }
    for i in 0..7 {
        let mut op = valid.clone();
        let b = &mut op["native"]["brush"];
        match i {
            0 => b["tip"] = json!({}),
            1 => b["texture"] = json!([1]),
            2 => b["dual"]["tip"] = json!({"coverage":[]}),
            3 => b["sequence"]["tips"] = json!([{}]),
            4 => b["sequence"] = Value::Null,
            5 => b["dual"] = Value::Null,
            _ => op["kind"] = "paint".into(),
        }
        assert!(!Step::new("异常结构",op).available());
    }
}

#[test]
fn batch_reuses_only_explicit_brush_sources_and_leaves_no_output_when_missing() {
    let b = pictured();
    let (_, op) = recorded(&b);
    let batch = Batch {
        inputs: (1..=2).map(|n| Item::Current(format!("{n}"),Box::new(sample()))).collect(),
        recipe: recipe(vec![Step::new("本机",op)]),
        colors: Colors::default(), options: BatchOptions::default(),
    };
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("output.zip");
    let ctx = Context::standalone();
    assert!(batch.write(&path,BUDGET,&ctx,|_|{}).is_err());
    assert!(!path.exists());
    let mut bank = LocalImages::default();
    bank.add_brush(&b);
    let report = batch.write_with_images(&path,BUDGET,&ctx,bank,|_|{}).unwrap();
    assert_eq!(report.succeeded,2);
    assert_eq!(zip::ZipArchive::new(File::open(path).unwrap()).unwrap().len(),3);
}
