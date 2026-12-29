use super::*;

const CAP:usize=64<<20;
fn fonts()->[Face<'static>;2]{
    [
        Face{key:"sans-serif",data:epaint_default_fonts::UBUNTU_LIGHT,index:0},
        Face{key:"monospace",data:epaint_default_fonts::HACK_REGULAR,index:0},
    ]
}
fn example(value:&str)->Spec{
    let mut spec=Spec::at(Point::new(33.,36.),800,[185,17,91],[255,255,255]);
    spec.value=value.into();
    spec
}
fn draw(spec:&Spec)->Rendering{
    render(spec,&fonts(),Viewport::full([380,230],Depth::Sixteen),CAP,&Context::standalone()).unwrap()
}
#[test]
fn utf16_selected_runs_survive_emoji_replacement_and_paragraphs_are_whole(){
    let mut t=example("A🌐BC\nDE");
    let emoji=Range::from_chars(&t.value,1,2);
    assert_eq!(emoji,Range::new(1,3));
    assert_eq!(emoji.slice(&t.value),"🌐");
    assert_eq!(emoji.chars(&t.value),[1,2]);
    t.set_character(emoji,CharacterPatch{weight:Some(true),..Default::default()});
    t.set_character(Range::new(1,4),CharacterPatch{underline:Some(true),..Default::default()});
    t.set_paragraph(emoji,ParagraphPatch{align:Some(Align::End),..Default::default()});
    assert!(t.character_at(1).underline&&t.character_at(1).weight);
    assert!(t.character_at(3).underline&&!t.character_at(3).weight);
    assert_eq!(t.paragraph_at(0).align,Align::End);
    assert_eq!(t.paragraph_at(6).align,Align::Left);
    t.set_ruby(emoji,"world",0.46);t.set_ruby(Range::new(6,8),"next",0.45);
    t.replace("AZBC\nDE".into(),emoji);
    assert_eq!(t.ruby.len(),1);assert_eq!(t.ruby[0].start,5);
    assert!(t.character_at(1).weight&&!t.character_at(2).weight);
    t.set_character(Range::default(),CharacterPatch{weight:Some(false),..Default::default()});
    assert!(!t.character_at(1).weight&&t.character_at(1).underline);
    t.clear_format(Range::default());assert!(t.runs.is_empty()&&t.paragraphs.is_empty());
    t.validate().unwrap();
}
#[test]
fn range_edits_respect_joined_graphemes_and_repeated_insertions(){
    let mut t=example("a\u{301}a");
    t.set_character(Range::new(0,1),CharacterPatch{italic:Some(true),..Default::default()});
    assert_eq!(t.runs[0].end,2);
    t.replace("aaa".into(),Range::new(0,2));
    t.validate().unwrap();
    let mut t=example("aaaaa");
    t.set_ruby(Range::new(2,4),"ab",0.56);
    t.replace("aaaaaa".into(),Range::new(1,1));
    assert_eq!(t.ruby[0].start,3);
    t.replace("aaaaa".into(),Range::new(2,2));
    assert_eq!(t.ruby[0].start,2);
}
#[test]
fn stroke_decorations_and_overlapping_letters_share_opacity(){
    let mut t=example("AA");
    t.character.stroke=5.;t.character.tracking=-850.;t.character.underline=true;
    t.character.strike=true;t.character.weight=true;t.character.opacity=0.5;
    let r=draw(&t);
    let mut count=0;
    for (_,tile) in r.pixels.iter(){
        for pixel in tile.pixels(){
            assert!(pixel[3]<=32768);
            if pixel[3]==32768{count+=1;}
        }
    }
    assert!(count>50);
    let mut v=Viewport::full([380,230],Depth::Eight);v.scale=0.75;
    let e=render(&t,&fonts(),v,CAP,&Context::standalone()).unwrap();
    assert!(!e.pixels.is_empty());
    assert!(e.pixels.iter().all(|(_,p)|p.pixels().iter().flatten().all(|v|v%257==0)));
}
#[test]
fn rotated_clip_layout_and_viewport_are_independent_of_page_origin(){
    let mut t=example("AVAVAVAVAV\nHi");
    t.x=96.;t.character.italic=true;t.character.stroke=1.;
    t.box_width=112.;t.box_height=64.;t.clip_box=true;
    let result=draw(&t);
    assert!(result.metrics.overflow&&result.metrics.rows>2);
    for y in 0..230{for x in 0..380{
        if !(96..208).contains(&x)||!(36..100).contains(&y){assert_eq!(result.pixels.pixel(x,y),[0;4]);}
    }}
    t.matrix=Pose{angle:18.,sx:1.1,sy:1.,shear:-7.}.matrix();
    let a=draw(&t);
    let mut v=Viewport::full([192,128],Depth::Sixteen);
    v.origin=Point::new(128.,0.);
    let b=render(&t,&fonts(),v,CAP,&Context::standalone()).unwrap();
    assert!(!b.pixels.is_empty());
    for y in 0..128{for x in 0..192{assert_eq!(a.pixels.pixel(128+x,y),b.pixels.pixel(x,y));}}
}
#[test]
fn wrapping_no_break_vertical_pairs_and_ruby_measurements(){
    let mut t=example("1212");
    t.vertical=true;t.flow=Flow::Ltr;
    let a=draw(&t);
    t.latin=Latin::Upright;
    let b=draw(&t);
    assert!(a.metrics.frame[3]<b.metrics.frame[3]);
    t.set_ruby(Range::new(0,2),"ab",0.44);
    assert!(draw(&t).metrics.frame[2]>b.metrics.frame[2]);
    t.box_height=t.character.size*2.;
    assert!(draw(&t).metrics.rows>=2);
    t.character.no_break=true;
    let c=draw(&t);
    assert_eq!(c.metrics.rows,1);assert!(c.metrics.overflow);
}
#[test]
fn font_import_is_bounded_and_stable_without_file_names(){
    let data=fonts()[1].data.to_vec();
    let ctx=Context::standalone();
    let font=decode_font(data.clone(),CAP,&ctx).unwrap();
    assert_eq!(font.data,data);
    assert!(!font.families.is_empty());
    let key=font.key(&font.families[0]);
    assert!(key.starts_with("MDLocal_"));
    let mut t=example("B");
    t.character.font=key.clone();
    let face=Face{key:&key,data:&font.data,index:0};
    assert!(!render(&t,&[face],Viewport::full([260,120],Depth::Eight),CAP,&ctx).unwrap().pixels.is_empty());
    assert!(decode_font(data,128,&ctx).is_err());
    for signature in [b"wOFF",b"wOF2",b"ttcf"]{
        let mut bogus=vec![0;96];bogus[..4].copy_from_slice(signature);
        bogus[8..12].copy_from_slice(&96u32.to_be_bytes());
        bogus[16..20].copy_from_slice(&u32::MAX.to_be_bytes());
        assert!(decode_font(bogus,CAP,&ctx).is_err());
    }
}
#[test]
fn all_warp_modes_deform_outlines_and_survive_roundtrip(){
    let mut t=example("Ink");
    t.x=110.;t.y=80.;
    let flat=draw(&t).metrics.ink.unwrap();
    for style in Envelope::ALL{
        t.warp=Warp{style,bend:0.63,horizontal:0.17,vertical:-0.12,..Default::default()};
        let deformed=draw(&t);
        assert!(!deformed.pixels.is_empty(),"{style:?}");
        if style!=Envelope::None{assert_ne!(flat,deformed.metrics.ink.unwrap(),"{style:?}");}
        t.warp.axis=Axis::Vertical;
        assert!(!draw(&t).pixels.is_empty());
        let value=serde_json::to_string(&t).unwrap();
        assert_eq!(serde_json::from_str::<Spec>(&value).unwrap(),t);
    }
}
#[test]
fn path_tangent_reverse_snapshot_and_offset_lines(){
    let mut t=example("Path\nText");
    t.path=Some(TextPath::new(21.,false));
    let a=draw(&t);
    assert!(!a.pixels.is_empty()&&a.metrics.rows==2);
    assert!(a.metrics.guide.len()>10);
    let mut path=TextPath::new(21.,true);
    let curve=Route::new(&path).unwrap();
    let p=curve.point(0.).0;
    assert!((curve.nearest(p)-path.start).abs()<0.01);
    path.reverse=true;path.fit=true;path.offset=2.;
    t.path=Some(path);assert!(!draw(&t).pixels.is_empty());
    let a=Point::new(0.,80.);let b=Point::new(217.,80.);
    t.path=Some(TextPath{mode:PathMode::Snapshot,nodes:vec![
        Node{x:a.x,y:a.y,enter:a,exit:Point::new(72.,-51.)},
        Node{x:b.x,y:b.y,enter:Point::new(175.,-50.),exit:b},
    ],..Default::default()});
    let r=draw(&t);
    assert!(r.metrics.guide.len()>10&&!r.pixels.is_empty());
}
#[test]
fn edits_are_atomic_and_never_serialize_the_fonts(){
    let mut doc=Document::new(16384,16384,Depth::Sixteen).unwrap();
    let mut t=example("Type");
    let ctx=Context::standalone();
    apply(&mut doc,None,&t,&fonts(),CAP,&ctx).unwrap();
    assert_eq!(doc.layers.len(),2);assert!(doc.stored_tiles()<=6);assert!(doc.assets.is_empty());
    assert_eq!(read(doc.active_layer()).unwrap(),t);
    let id=doc.active;let backup=doc.active_layer().pixels.clone();
    let mut missing=t.clone();missing.character.font="unknown unsupported family".into();
    assert!(apply(&mut doc,Some(id),&missing,&fonts(),CAP,&ctx).is_err());
    assert!(apply(&mut doc,Some(id),&t,&fonts(),2048,&ctx).is_err());
    doc.active_mut().lock_position=true;t.x+=5.;
    assert!(apply(&mut doc,Some(id),&t,&fonts(),CAP,&ctx).is_err());
    assert!(backup.same(&doc.active_layer().pixels));
    assert!(rasterize(doc.active_mut()).unwrap());
    assert!(!is_text(doc.active_layer()));assert!(backup.same(&doc.active_layer().pixels));
}
#[test]
fn mds1_partial_styles_can_be_moved_without_touching_unrelated_data(){
    let mut l=Layer::empty(1,"origin");
    let value=serde_json::json!({"groupId":"x","text":{
        "font":"sans-serif","size":20,"x":14,"y":33,"spacing":1.2,"stroke":0,"value":"AB",
        "runs":[{"start":0,"end":1,"style":{"tracking":40,"weight":true}}],
        "warp":{"style":"arcUpper","bend":0.25}}});
    l.metadata.insert("mds1.row".into(),value.to_string().into());
    assert!(is_text(&l));
    assert!(transform(&mut l,[0.,1.,-1.,0.,75.,0.]).unwrap());
    let t=read(&l).unwrap();
    assert_eq!([t.x,t.y],[42.,14.]);assert_eq!(t.warp.style,Envelope::ArcUpper);
    assert!(t.character_at(0).weight&&!t.character_at(1).weight);
    let other:serde_json::Value=serde_json::from_str(&l.metadata["mds1.row"]).unwrap();
    assert_eq!(other,serde_json::json!({"groupId":"x"}));
    let at=Point::new(9.,8.);
    let roundtrip=t.local(t.world(at));
    assert!((at-roundtrip).length()<0.001);
}

#[test]
fn local_guides_follow_line_layout_clipping_affine_motion_and_rasterization(){
    let mut d=Document::new(350,220,Depth::Sixteen).unwrap();
    let ctx=Context::standalone();
    let mut text=example("Ink\nReed");
    text.character.size=30.;
    let m=apply(&mut d,None,&text,&fonts(),CAP,&ctx).unwrap();
    let id=d.active;
    let a=d.active_layer().metadata[METRICS].clone();
    let data:serde_json::Value=serde_json::from_str(&a).unwrap();
    assert_eq!(serde_json::from_value::<Vec<[[f32;2];2]>>(data["baselines"].clone()).unwrap(),m.baselines);
    assert_eq!(m.baselines.len(),2);
    assert_eq!(m.baselines[0][0][1],30.*0.82);
    assert!(m.baselines[0][0][0]<m.baselines[0][1][0]);
    transform(d.active_mut(),[0.,1.,-1.,0.,100.,10.]).unwrap();
    assert_eq!(d.active_layer().metadata[METRICS],a);
    text.vertical=true;
    let v=apply(&mut d,Some(id),&text,&fonts(),CAP,&ctx).unwrap();
    assert_eq!(v.baselines.len(),2);
    assert_eq!(v.baselines[0][0][0],v.baselines[0][1][0]);
    assert!(v.baselines[0][0][1]<v.baselines[0][1][1]);
    text.vertical=false;text.box_height=32.;text.clip_box=true;
    let c=apply(&mut d,Some(id),&text,&fonts(),CAP,&ctx).unwrap();
    assert_eq!(c.baselines.len(),1);
    text.warp.style=Envelope::ArcUpper;text.warp.bend=0.7;
    apply(&mut d,Some(id),&text,&fonts(),CAP,&ctx).unwrap();
    assert!(!d.active_layer().metadata.contains_key(METRICS));
    text.warp=Default::default();
    apply(&mut d,Some(id),&text,&fonts(),CAP,&ctx).unwrap();
    assert!(d.active_layer().metadata.contains_key(METRICS));
    rasterize(d.active_mut()).unwrap();
    assert!(!d.active_layer().metadata.contains_key(METRICS));
}
