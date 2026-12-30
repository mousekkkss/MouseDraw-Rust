use super::*;

#[test]
fn shared_crop_original_pays_for_encoding_and_recovers_every_hidden_channel(){
    let ctx=Context::standalone();
    let mut d=Document::new(16_384,128,Depth::Sixteen).unwrap();
    let mut pixels=Tiles::default();
    let hidden=[515,6,65_017,0];
    pixels.row_mut(0,0,16_384)[0]=hidden;
    let page=pixels.tile([0,0]).unwrap().clone();
    for x in 1..128{pixels.set([x,0],Some(page.clone()));}
    d.active_mut().pixels=pixels.clone();
    assert!(preserve_for_warp(&mut d,&mut Work::new(&ctx,2<<20)).is_err());
    assert!(d.active_layer().pixels.same(&pixels));
    assert!(!can_restore(&d));
    preserve_for_warp(&mut d,&mut Work::new(&ctx,12<<20)).unwrap();
    assert!(can_restore(&d));
    d.active_mut().pixels=Tiles::default();
    restore(&mut d,&mut Work::new(&ctx,12<<20)).unwrap();
    assert_eq!(d.active_layer().pixels.pixel(127*128,0),hidden);
    assert!(!can_restore(&d));
    assert!(Arc::ptr_eq(d.active_layer().pixels.tile([0,0]).unwrap(),
        d.active_layer().pixels.tile([127,0]).unwrap()));
}

#[test]
fn earlier_archives_cannot_be_stitched_by_forged_native_offsets_or_replace_newer_edits(){
    let ctx=Context::standalone();
    let mut d=image();
    let prior=d.dimensions();
    d.metadata.insert("mds1.root".into(),r#"{"cropSource":{"data":0,"width":1,"height":1}}"#.into());
    d.metadata.insert("mds1.parts".into(),"[[8]]".into());
    d.assets.insert("mds1.asset.0".into(),b"MDS\x1a0001".to_vec().into());
    assert!(can_restore(&d)&&!can_reveal(&d));
    assert!(restore(&mut d,&mut Work::new(&ctx,64<<20)).is_err());
    assert_eq!(d.dimensions(),prior);
    d.metadata.insert(SOURCE.into(),r#"{"offset":[4,8]}"#.into());
    assert!(reveal(&mut d,&mut Work::new(&ctx,64<<20)).is_err());
    assert!(restore(&mut d,&mut Work::new(&ctx,64<<20)).is_err());
    d.metadata.remove(SOURCE);
    reframe(&mut d,[70,60],[-10,-15],true,&mut Work::new(&ctx,64<<20)).unwrap();
    assert!(can_reveal(&d));
    assert!(restore(&mut d,&mut Work::new(&ctx,32)).is_err());
    assert_eq!(d.dimensions(),[70,60]);
    restore(&mut d,&mut Work::new(&ctx,64<<20)).unwrap();
    assert_eq!(d.dimensions(),prior);
    assert!(can_restore(&d)&&!can_reveal(&d));
    assert_eq!(d.active_layer().pixels.pixel(1,12),[99,22,0,65535]);
}

fn image()->Document{
    let mut d=Document::new(385,132,Depth::Sixteen).unwrap();
    d.active_mut().pixels.row_mut(1,12,385)[0]=[99,22,0,65535];
    d.active_mut().pixels.row_mut(300,84,385)[0]=[44,3,12,194];
    d.active_mut().pixels.row_mut(90,32,385)[0]=[222;4];
    let mut l=Layer::empty(2,"隐藏");
    l.visible=false;
    l.pixels.row_mut(383,4,385)[0]=[7,9,3,0];
    l.mask_default=FULL;
    l.mask=Some(Tiles::default());
    l.mask.as_mut().unwrap().row_mut_with(381,2,385,alpha(FULL))[0]=alpha(44);
    d.layers.push(l);
    d.planes.insert("A".into(),d.active_layer().pixels.clone());
    d
}

#[test]
fn stacked_crops_reveal_edited_rings_and_zero_alpha_samples_after_reopening(){
    let c=Context::standalone();let mut w=Work::new(&c,128<<20);
    let mut d=image();
    reframe(&mut d,[150,95],[-50,-5],true,&mut w).unwrap();
    assert_eq!(d.layers[0].pixels.pixel(40,27),[222;4]);
    d.active_mut().pixels.row_mut(40,27,150)[0]=[111;4];
    d.active_mut().pixels.row_mut(132,35,150)[0]=[177;4];
    reframe(&mut d,[94,61],[-32,-17],true,&mut w).unwrap();
    assert!(can_reveal(&d));
    assert_eq!(d.assets.len(),1);
    d.active_mut().pixels.row_mut(8,10,94)[0]=CLEAR;
    let bytes=mds::encode(&d,1,&c).unwrap();
    let mut opened=mds::decode_with_limit(&bytes,64<<20,&c).unwrap();
    reveal(&mut opened,&mut w).unwrap();
    assert_eq!(opened.dimensions(),[385,132]);
    assert_eq!(opened.active_layer().pixels.pixel(90,32),CLEAR);
    assert_eq!(opened.active_layer().pixels.pixel(182,40),[177;4]);
    assert_eq!(opened.active_layer().pixels.pixel(300,84),[44,3,12,194]);
    assert_eq!(opened.layers[1].pixels.pixel(383,4),[7,9,3,0]);
    assert_eq!(opened.layers[1].mask.as_ref().unwrap().pixel(381,2),alpha(44));
    assert_eq!(opened.planes["A"].pixel(1,12),[99,22,0,65535]);
    assert!(!can_restore(&opened));
    restore(&mut d,&mut w).unwrap();
    assert_eq!(d.active_layer().pixels.pixel(90,32),[111;4]);
}
#[test]
fn clearing_a_cropped_layer_does_not_resurrect_pixels_or_a_reused_layer_id(){
    let c=Context::standalone();let mut w=Work::new(&c,64<<20);
    let mut d=image();
    reframe(&mut d,[200,120],[-32,-2],true,&mut w).unwrap();
    let mut editor=mousedraw_canvas::Editor::new(d);
    editor.clear_layer().unwrap();
    let mut d=editor.snapshot().1;
    d.layers[1]=Layer::empty(2,"重建");
    reveal(&mut d,&mut w).unwrap();
    assert!(d.layers.iter().all(|l|l.pixels.is_empty()&&l.mask.is_none()));
    assert_eq!(d.planes["A"].pixel(1,12),[99,22,0,65535]);
}
#[test]
fn trim_tolerance_direction_padding_and_hidden_layer_are_independent(){
    let c=Context::standalone();let w=Work::new(&c,64<<20);
    let d=image();
    let mut t=Trim::default();
    assert_eq!(t.detect(&d,&w).unwrap(),[1,12,301,85]);
    t.threshold=1;t.padding=3;t.sides=[false,true,true,true];
    assert_eq!(t.detect(&d,&w).unwrap(),[0,0,5,16]);
    t.reference=Reference::Last;
    assert_eq!(t.detect(&d,&w).unwrap(),[0,0,5,16]);
    let mut corners=Document::new(259,4,Depth::Sixteen).unwrap();
    fill(&mut corners,Pass::solid([345,567,893,FULL]),&mut Work::new(&c,5<<20)).unwrap();
    corners.active_mut().pixels.row_mut(129,1,259)[0]=CLEAR;
    t.sides=[true;4];t.padding=0;
    assert_eq!(t.detect(&corners,&w).unwrap(),[129,1,130,2]);
}
#[test]
fn discard_is_explicit_and_corruption_never_installs_a_partial_restore(){
    let c=Context::standalone();let mut w=Work::new(&c,64<<20);
    let mut d=image();
    assert!(mds::encode_embedded(&d,120,&c).is_err());
    reframe(&mut d,[209,90],[-10,3],true,&mut w).unwrap();
    assert!(can_restore(&d));
    d.assets.insert(SOURCE.into(),Arc::from([5u8;17]));
    let snapshot=d.active_layer().pixels.clone();
    assert!(restore(&mut d,&mut w).is_err());
    assert!(snapshot.same(&d.active_layer().pixels));
    reframe(&mut d,[200,81],[-9,0],false,&mut w).unwrap();
    assert!(!can_restore(&d));
}
#[test]
fn outward_crop_can_uncover_sides_of_previous_crops(){
    let c=Context::standalone();let mut w=Work::new(&c,64<<20);
    let mut d=image();
    reframe(&mut d,[130,90],[-20,-3],true,&mut w).unwrap();
    reframe(&mut d,[320,98],[10,0],true,&mut w).unwrap();
    assert_eq!(d.active_layer().pixels.pixel(290,81),[44,3,12,194]);
    assert!(can_reveal(&d));
    preserve_for_warp(&mut d,&mut w).unwrap();
    assert!(!can_reveal(&d));
    assert!(can_restore(&d));
    restore(&mut d,&mut w).unwrap();
    assert_eq!(d.active_layer().pixels.pixel(1,12),[99,22,0,FULL]);
}
