use super::*;
#[test]
fn large_virtual_paper_has_only_interior_and_edge_allocations(){
    let ctx=Context::standalone();
    let mut d=Document::new(16385,8193,Depth::Sixteen).unwrap();
    let p=[321,50102,7222,65535];d.paper=Some(p);
    visibility(&mut d,false);assert_eq!(hidden(&d),Some(p));
    release(&mut d,"展开",&mut Work::new(&ctx,4<<20)).unwrap();
    assert!(d.paper.is_none()&&!d.active_layer().visible);
    let distinct=d.active_layer().pixels.iter().map(|(_,t)|Arc::as_ptr(t)).collect::<BTreeSet<_>>();
    assert_eq!(distinct.len(),4);
    d.active_mut().pixels.row_mut(0,0,16385)[0]=CLEAR;
    assert_eq!(d.active_layer().pixels.pixel(128,0),p);
    assert_eq!(d.active_layer().pixels.pixel(16384,8192),p);
    assert_eq!(d.active_layer().pixels.pixel(16385,8192),CLEAR);
    assert!(!has_paper(&d));
}
#[test]
fn merged_image_background_cannot_be_recoloured_or_forged_by_name(){
    let ctx=Context::standalone();let mut w=Work::new(&ctx,8<<20);
    for depth in [Depth::Eight,Depth::Sixteen]{
        let mut d=Document::new(140,34,depth).unwrap();
        let id=d.active;d.paper=None;
        d.active_mut().name="纸张".into();d.active_mut().locked=true;
        assert!(!has_paper(&d));d.active_mut().locked=false;
        d.active_mut().pixels.row_mut(5,7,140)[0]=[815,19023,245,31111];
        d.active_mut().opacity=54091;
        let bg=[0,65535,0,65535];
        let mut reference=d.clone();reference.paper=Some(bg);
        let before=quantize(flatten_tile(&reference,[0,0],true)[7*128+5],depth);
        as_background(&mut d,bg,&mut w).unwrap();
        assert_eq!(background(&d).unwrap().id,id);
        assert_eq!(d.active_layer().pixels.pixel(5,7),before);
        assert_eq!(d.active_layer().pixels.pixel(138,31),bg);
        assert!(color(&mut d,false,[FULL;4],"纸张",&mut w).is_err());
        assert!(as_background(&mut d,bg,&mut w).is_err());
        release(&mut d,"图像",&mut w).unwrap();
        assert_eq!(d.active,id);assert!(!d.active_layer().locked);
        assert_eq!(d.active_layer().pixels.pixel(5,7),before);
        assert_eq!(d.layers.len(),1);assert!(background(&d).is_none());
    }
}
#[test]
fn low_memory_and_linked_reference_changes_are_atomic(){
    let ctx=Context::standalone();
    let mut d=Document::new(111,237,Depth::Eight).unwrap();
    assert!(release(&mut d,"图层",&mut Work::new(&ctx,8)).is_err());
    assert!(d.paper.is_some());assert_eq!(d.layers.len(),1);
    d.layers.push(Layer::empty(2,"线稿"));
    d.layers[1].metadata.insert(ROW.into(),r#"{"unknown":42}"#.into());
    toggle_reference(&mut d,&[1,2]).unwrap();
    assert!(d.layers.iter().all(reference));
    toggle_reference(&mut d,&[1]).unwrap();assert!(!reference(&d.layers[0]));
    assert!(reference(&d.layers[1]));assert!(d.layers[1].metadata[ROW].contains("unknown"));
    d.layers[1].metadata.insert(ROW.into(),"broken".into());
    assert!(toggle_reference(&mut d,&[1,2]).is_err());
    assert!(!reference(&d.layers[0]));
}
