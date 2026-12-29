use super::*;
use mousedraw_canvas::vector_mask;
use mousedraw_paths::{Kind,Mask,Paths,Point,Primitive,Work};

fn make(ctx:&Context)->Document{
    let mut d=Document::new(271,59,Depth::Sixteen).unwrap();
    d.paper=None;
    d.active_mut().pixels.row_mut(127,18,271)[0]=[5147,781,41245,63211];
    let mut brush=Selection::new(d.dimensions(),50000);
    brush.row_mut(127,18)[0]=16231;
    brush.install_mask(d.active_mut());
    let path=Primitive::new(Kind::Rect,Point::new(127.25,0.),Point::new(241.,48.)).build("box").unwrap();
    let mut mask=Mask::new(Paths::single(path));
    mask.density=0.703125;
    mask.linked=false;
    mousedraw_paths::set_mask(&mut d,1,Some(&mask),Work::new(ctx,LIMIT)).unwrap();
    d
}

#[test]
fn export_and_reopen_keep_independent_brush_and_editable_vector_mask(){
    let ctx=Context::standalone();
    let dir=tempdir().unwrap();
    let original=make(&ctx);
    let mut d=original.clone();
    let name=vector_mask::key(1);
    for n in 0..2{
        let p=dir.path().join(format!("mask-{n}.mds"));
        let before=d.planes[&name].clone();
        write_with_limit(&p,&d,&[],write_reservation(&d),&ctx).unwrap();
        assert!(d.planes[&name].same(&before));
        d=load(&p);
        assert!(!d.planes.contains_key(&name));
        assert_eq!(d.active_layer().mask_weight(127,18),16231);
        assert_eq!(d.active_layer().pixels.pixel(127,18),[5147,781,41245,63211]);
        let mask=mousedraw_paths::layer_mask(d.active_layer()).unwrap().unwrap();
        assert!(!mask.linked);
        assert_eq!(mask.density,0.703125);
        mousedraw_paths::rebuild_masks(&mut d,&ctx,LIMIT).unwrap();
        for x in 0..d.width{
            assert_eq!(vector_mask::weight(&d,d.active_layer(),x,18),
                vector_mask::weight(&original,original.active_layer(),x,18));
        }
    }
}

#[test]
fn stale_or_unbound_cache_is_never_dropped_and_budget_errors_leave_no_file(){
    let ctx=Context::standalone();
    let dir=tempdir().unwrap();
    let p=dir.path().join("declined.mds");
    let d=make(&ctx);
    let key=vector_mask::key(1);
    for case in 0..7{
        let mut copy=d.clone();
        match case{
            0=>copy.planes.get_mut(&key).unwrap().row_mut(127,18,271)[0][3]^=1,
            1=>copy.planes.get_mut(&key).unwrap().row_mut(127,18,271)[0][0]=1,
            2=>{copy.active_mut().metadata.remove(vector_mask::BASE);}
            3=>{copy.active_mut().metadata.remove(manifest::ROW);}
            4=>{copy.planes.remove(&key);}
            5=>{copy.planes.insert("future".into(),Tiles::default());}
            _=>{copy.active_mut().metadata.insert(vector_mask::BASE.into(),"123".into());}
        }
        assert!(write(&p,&copy,&[],&ctx).is_err(),"{case}");
        assert!(!p.exists());
    }
    assert!(write_with_limit(&p,&d,&[],256,&ctx).is_err());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(),0);
}

#[test]
fn constant_inverted_background_mask_needs_no_materialized_page(){
    let ctx=Context::standalone();
    let dir=tempdir().unwrap();
    let mut d=Document::new(512,3,Depth::Eight).unwrap();
    let all=Primitive::new(Kind::Rect,Point::ZERO,Point::new(512.,3.)).build("full").unwrap();
    mousedraw_paths::set_mask(&mut d,1,Some(&Mask::new(Paths::single(all))),Work::new(&ctx,LIMIT)).unwrap();
    let (cache,base)=vector_mask::get(&d,1).unwrap();
    assert!(cache.is_empty());
    assert_eq!(base,u16::MAX);
    let p=dir.path().join("full.mds");
    write(&p,&d,&[],&ctx).unwrap();
    let mut imported=load(&p);
    mousedraw_paths::rebuild_masks(&mut imported,&ctx,LIMIT).unwrap();
    assert_eq!(vector_mask::get(&imported,1).unwrap().1,base);
}
