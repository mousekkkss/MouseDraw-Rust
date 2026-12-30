use super::*;
fn original()->Document{
    let mut d=Document::new(259,133,Depth::Sixteen).unwrap();
    let mut l=Layer::empty(2,"隐藏");
    l.visible=false;
    l.mask=Some(Tiles::default());
    l.mask_default=FULL;
    let mut saved=Tiles::default();
    let mut s=Selection::new(d.dimensions(),FULL);
    for (x,y) in [(0,0),(127,1),(128,2),(256,129),(258,132),(225,127),(35,42)]{
        let c=[1000+x as u16,10000+y as u16,53,if x==35{0}else{43929}];
        d.active_mut().pixels.row_mut(x,y,259)[0]=c;
        l.pixels.row_mut(x,y,259)[0]=[511,18,14,257];
        l.mask.as_mut().unwrap().row_mut_with(x,y,259,alpha(FULL))[0]=alpha(15323);
        saved.row_mut(x,y,259)[0]=alpha(32769);
        s.row_mut(x,y)[0]=23743;
    }
    mousedraw_canvas::vector_mask::set(&mut d,1,Some(&s)).unwrap();
    d.selection=Some(s);
    d.layers.push(l);
    d.planes.insert("alpha".into(),saved);
    d
}
#[test]
fn odd_canvas_quarter_turns_are_lossless_even_on_hidden_rgb_and_a16_planes(){
    let ctx=Context::standalone();let mut w=Work::new(&ctx,64<<20);
    let mut d=original();
    let baseline=d.clone();
    for i in 0..4{
        Layout::turn(d.dimensions(),Basis::Clockwise).apply(&mut d,&mut w).unwrap();
        if i==0{
            assert_eq!(d.dimensions(),[133,259]);
            assert_eq!(d.active_layer().pixels.pixel(1,258),CLEAR);
            assert_eq!(d.active_layer().pixels.pixel(0,258),[1258,10132,53,43929]);
            assert_eq!(d.planes["alpha"].pixel(130,128),alpha(32769));
            let layer=d.active_layer();
            assert_eq!(mousedraw_canvas::vector_mask::weight(&d,layer,130,128),23743);
            assert_eq!(mousedraw_canvas::vector_mask::weight(&d,layer,131,128),FULL);
            assert_eq!(d.layers[1].mask.as_ref().unwrap().pixel(130,128),alpha(15323));
            assert_eq!(d.layers[1].mask.as_ref().unwrap().pixel(131,128),alpha(FULL));
            assert_eq!(d.selection.as_ref().unwrap().value(130,128),23743);
            assert_eq!(d.selection.as_ref().unwrap().value(132,12),FULL);
        }
    }
    for y in 0..d.height{
        for x in 0..d.width{
            assert_eq!(d.active_layer().pixels.pixel(x,y),baseline.active_layer().pixels.pixel(x,y));
            assert_eq!(d.planes["alpha"].pixel(x,y),baseline.planes["alpha"].pixel(x,y));
            assert_eq!(d.selection.as_ref().unwrap().value(x,y),baseline.selection.as_ref().unwrap().value(x,y));
        }
    }
}
#[test]
fn outward_crop_leaves_old_area_selected_and_reuses_aligned_interior_pages(){
    let ctx=Context::standalone();let mut w=Work::new(&ctx,32<<20);
    let mut d=original();
    let p=d.active_layer().pixels.tile([0,0]).unwrap().clone();
    let layout=Layout::crop(d.dimensions(),[-128,-128,280,152]).unwrap();
    layout.apply(&mut d,&mut w).unwrap();
    assert_eq!(d.dimensions(),[408,280]);
    assert!(Arc::ptr_eq(&p,d.active_layer().pixels.tile([1,1]).unwrap()));
    let s=d.selection.as_ref().unwrap();
    assert_eq!(s.value(0,1),0);assert_eq!(s.value(127,129),0);
    assert_eq!(s.value(128,128),23743);assert_eq!(s.value(129,130),FULL);
    assert_eq!(s.value(387,260),0);
    assert_eq!(d.active_layer().pixels.pixel(127,129),CLEAR);
}
#[test]
fn empty_huge_document_allocates_only_its_one_populated_page(){
    let ctx=Context::standalone();let mut w=Work::new(&ctx,1<<20);
    let mut d=Document::new(65536,65536,Depth::Sixteen).unwrap();
    let v=[9973,1,8,33121];
    d.active_mut().pixels.row_mut(65535,0,65536)[0]=v;
    Layout::turn(d.dimensions(),Basis::FlipX).apply(&mut d,&mut w).unwrap();
    assert_eq!(d.stored_tiles(),1);
    assert_eq!(d.active_layer().pixels.pixel(0,0),v);
}
#[test]
fn transparent_colours_do_not_bleed_into_visible_area_samples(){
    let ctx=Context::standalone();let mut w=Work::new(&ctx,8<<20);
    let mut d=Document::new(2,1,Depth::Sixteen).unwrap();
    d.active_mut().pixels.row_mut(0,0,2).copy_from_slice(&[[FULL,0,0,0],[0,105,41887,FULL]]);
    d.selection=Some(Selection::rectangle([2,1],[0,0],[1,1]));
    resize(&mut d,[1,1],Kernel::Area,&mut w).unwrap();
    assert_eq!(d.active_layer().pixels.pixel(0,0),[0,105,41887,32768]);
    assert_eq!(d.selection.as_ref().unwrap().value(0,0),32768);
}
#[test]
fn every_resampler_preserves_flat_tones_at_seams_and_edges(){
    let ctx=Context::standalone();let mut w=Work::new(&ctx,32<<20);
    let p=[12,155,32227,41869];
    for k in [Kernel::Nearest,Kernel::Linear,Kernel::Cubic,Kernel::Lanczos,Kernel::Area]{
        let mut d=Document::new(257,19,Depth::Sixteen).unwrap();
        fill(&mut d,Pass::solid(p),&mut w).unwrap();
        resize(&mut d,[130,21],k,&mut w).unwrap();
        for y in 0..21{for x in 0..130{assert_eq!(d.active_layer().pixels.pixel(x,y),p,"{k:?} @ {x},{y}");}}
    }
}
#[test]
fn precision_changes_leave_extra_channels_and_transaction_failure_intact(){
    let ctx=Context::standalone();let mut w=Work::new(&ctx,8<<20);
    let mut d=original();
    let old=d.active_layer().pixels.clone();
    assert!(Layout::turn(d.dimensions(),Basis::FlipY).apply(&mut d,&mut Work::new(&ctx,BYTES)).is_err());
    assert!(old.same(&d.active_layer().pixels));
    change_depth(&mut d,Depth::Eight,&mut w).unwrap();
    assert_eq!(d.active_layer().pixels.pixel(258,132),quantize([1258,10132,53,43929],Depth::Eight));
    assert_eq!(d.planes["alpha"].pixel(258,132),alpha(32769));
    change_depth(&mut d,Depth::Sixteen,&mut w).unwrap();
    assert_eq!(d.depth,Depth::Sixteen);
}

#[test]
fn resizing_projects_the_feather_distance_without_changing_the_source_mask(){
    let ctx=Context::standalone();
    let mut w=Work::new(&ctx,32<<20);
    let mut d=Document::new(256,96,Depth::Sixteen).unwrap();
    d.active_mut().mask=Some(Tiles::default());
    d.active_mut().mask_default=FULL;
    d.active_mut().set_mask_feather(2.25).unwrap();
    let small=proxy(&d,[128,48],Kernel::Area,&mut w).unwrap();
    assert_eq!(small.active_layer().mask_feather(),1.125);
    assert_eq!(d.active_layer().mask_feather(),2.25);
    resize(&mut d,[512,192],Kernel::Cubic,&mut w).unwrap();
    assert_eq!(d.active_layer().mask_feather(),4.5);
    assert!(d.active_layer().mask.as_ref().unwrap().is_empty());
}
