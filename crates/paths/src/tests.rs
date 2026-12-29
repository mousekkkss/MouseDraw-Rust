use super::*;
use mousedraw_canvas::{Depth,vector_mask};
fn p(x:f64,y:f64)->Point{Point::new(x,y)}
fn rect(id:&str,a:Point,b:Point)->Curve{Primitive::new(Kind::Rect,a,b).build(id).unwrap()}
fn run(f:impl FnOnce(Work<'_>)){let ctx=Context::standalone();f(Work::new(&ctx,24<<20));}

#[test]
fn split_preserves_cubic_and_bounds(){
    let mut c=Curve::polyline("a",[p(0.,0.),p(100.,0.)],false);
    c.nodes[0].exit=p(0.,100.);c.nodes[1].enter=p(100.,100.);
    let original=c.segments().next().unwrap();
    assert!((c.bounds().unwrap().max.y-75.).abs()<1e-8);
    c.insert(0,0.25).unwrap();
    let parts:Vec<_>=c.segments().collect();
    for i in 0..100{
        let t=i as f64/100.;
        let x=if t<0.25{parts[0].eval(t/0.25)}else{parts[1].eval((t-0.25)/0.75)};
        assert!((x-original.eval(t)).norm()<1e-9);
    }
    let m=Affine::rotate(0.7).then(Affine::scale(2.,0.25)).around(p(7.,28.));
    assert!((m.inverse().unwrap().map(m.map(p(2.,3.)))-p(2.,3.)).norm()<1e-9);
}
#[test]
fn handles_and_interior_hits_are_independent(){
    let mut paths=Paths::single(rect("a",p(5.,4.),p(33.,33.)));
    paths.items[0].nodes[0].exit=p(19.,3.);
    assert_eq!(paths.hit(p(19.,3.),3.,true,false).unwrap().part,Handle::Out);
    assert_eq!(paths.hit(p(23.,20.),2.,false,true).unwrap().part,Handle::Interior);
    assert!(paths.hit(p(23.,20.),2.,false,false).is_none());
    assert_eq!(paths.hit(p(33.,17.),1.,false,false).unwrap().part,Handle::Edge);
}
#[test]
fn rounded_and_star_primitives_keep_live_controls(){
    let mut r=Primitive::new(Kind::Rect,Point::ZERO,p(33.,9.));
    r.corners=[6.,8.,4.,2.];let mut c=r.build("r").unwrap();
    assert!((4..=8).contains(&c.nodes.len()));
    r.w=59.;r.rebuild(&mut c).unwrap();
    assert!((c.bounds().unwrap().max.x-59.).abs()<1e-7);
    r.kind=Kind::Star;r.sides=7;r.inset=40.;r.radius=1.;
    r.rebuild(&mut c).unwrap();assert_eq!(c.nodes.len(),28);
    let mut star=c.clone();star.reverse();star.reverse();assert_eq!(star,c);
}
#[test]
fn named_paths_and_unknown_metadata_round_trip(){
    let mut d=Document::new(100,100,Depth::Sixteen).unwrap();
    d.metadata.insert(ROOT.into(),r#"{"other":123,"extra":{"future":true}}"#.into());
    let mut x=Paths::single(rect("r",Point::ZERO,p(20.,30.)));
    x.rest.insert("extraTest".into(),json!(12));
    x.items[0].style.rest.insert("future".into(),json!(true));
    set_work(&mut d,Some(&x)).unwrap();let mut b=book(&d).unwrap();
    let id=b.add("窗口",x.clone()).unwrap();b.add("窗口",x.clone()).unwrap();
    b.clip=Some(Clip{id:id.clone(),flatness:0.25,rest:Extras::new()});
    set_book(&mut d,&b).unwrap();let saved=work_path(&d).unwrap().unwrap();
    assert_eq!(saved,x);assert_eq!(book(&d).unwrap(),b);
    assert_eq!(b.items[1].name,"窗口 2");
    let value:Value=serde_json::from_str(&d.metadata[ROOT]).unwrap();
    assert_eq!(value["extra"]["future"],true);assert_eq!(value["other"],123);
    assert!(value["extra"]["workPath"]["items"][0]["nodes"][0]["x"].is_number());
    b.remove(&id);assert!(b.clip.is_none());
}
#[test]
fn broken_nodes_and_missing_references_are_rejected(){
    let mut x=Paths::single(rect("r",Point::ZERO,p(4.,6.)));
    x.items.push(x.items[0].clone());assert!(x.validate().is_err());
    x.items.pop();x.items[0].nodes[1].enter.y=f64::NAN;assert!(x.validate().is_err());
    let b=Book{clip:Some(Clip{id:"gone".into(),flatness:2.,rest:Extras::new()}),..Default::default()};
    assert!(b.validate().is_err());
}
#[test]
fn coverage_is_sparse_and_boolean_alpha_is_a16(){
    run(|w|{
        let mut paths=Paths::single(rect("all",Point::ZERO,p(65536.,65536.)));
        let mut hole=rect("hole",p(127.25,17.),p(130.,44.));hole.style.op=Some(Op::Subtract);
        paths.push(hole).unwrap();
        let result=coverage(&paths,[65536;2],true,w).unwrap();
        assert_eq!(result.base(),FULL);assert!(result.bytes()<=2*mask::PAGE_BYTES);
        assert_eq!(result.value(126,17),FULL);assert_eq!(result.value(129,21),0);
        assert!((16383..=16384).contains(&result.value(127,19)));
        assert!(project(&paths,[65536;2],w).is_err());
    });
}
#[test]
fn trace_crosses_tiles_and_preserves_islands_holes_and_diagonals(){
    run(|w|{
        for base in [0,FULL]{
            let mut src=Selection::new([270,154],base);
            for y in 121..140{
                for x in 118..151{
                    if !(123..134).contains(&x)||!(124..132).contains(&y){src.row_mut(x,y)[0]=!base;}
                }
            }
            src.row_mut(151,140)[0]=!base;
            let result=trace(&src,32768,0.,w).unwrap();
            let back=coverage(&result,src.size(),true,w).unwrap();
            for y in 0..154{for x in 0..270{assert_eq!(src.value(x,y),back.value(x,y),"at {x},{y}");}}
        }
    });
}
#[test]
fn exact_words_and_stroke_keep_sub_byte_color(){
    run(|w|{
        let mut c=rect("shade",p(0.,0.),p(140.,5.));
        let exact=[255,4097,32800];c.fill=hex(exact);c.style.fill16=Some(exact);
        let mut s=Paths::single(c);
        let mut l=Curve::polyline("ink",[p(2.,12.),p(131.,12.)],false);
        l.width=3.;l.style.cap=Cap::Round;l.color="#ff0000".into();
        s.push(l).unwrap();
        let pixels=project(&s,[143,18],w).unwrap();
        assert_eq!(pixels.pixel(129,2),[255,4097,32800,FULL]);
        assert_eq!(pixels.pixel(128,12),[FULL,0,0,FULL]);
        assert!(pixels.pixel(1,12)[3]>0);assert_eq!(pixels.pixel(1,16),[0;4]);
    });
}
#[test]
fn mask_rebuild_and_transform_leave_unlinked_pixel_data_alone(){
    run(|w|{
        let mut d=Document::new(40,20,Depth::Sixteen).unwrap();
        let id=d.active;
        let grid=Selection::new(d.dimensions(),23647);grid.install_mask(d.active_mut());
        let mut m=Mask::new(Paths::single(rect("part",p(6.,2.),p(20.,15.))));
        m.linked=false;m.density=0.5;
        set_mask(&mut d,id,Some(&m),w).unwrap();
        set_work(&mut d,Some(&m.vector)).unwrap();put_layer_vector(d.active_mut(),Some(&m.vector)).unwrap();
        transform(&mut d,Some(&[id]),|[x,y]|[x+1.,y]).unwrap();
        let vector=layer_vector(d.active_layer()).unwrap().unwrap();
        assert_eq!(vector.bounds().unwrap().min,p(7.,2.));
        assert_eq!(layer_mask(d.active_layer()).unwrap().as_ref(),Some(&m));
        transform(&mut d,None,|[x,y]|[x+10.,y]).unwrap();
        let original=d.active_layer().metadata[ROW].clone();
        assert!(transform(&mut d,None,|_|[f64::NAN,1.]).is_err());
        assert_eq!(&d.active_layer().metadata[ROW],&original);
        rebuild_masks(&mut d,w.ctx,w.budget).unwrap();
        assert_eq!(vector_mask::weight(&d,d.active_layer(),18,4),FULL);
        assert_eq!(vector_mask::weight(&d,d.active_layer(),9,4),32767);
        assert_eq!(d.active_layer().mask_default,23647);
        set_mask(&mut d,id,None,w).unwrap();
        assert!(vector_mask::get(&d,id).is_none());assert!(layer_mask(d.active_layer()).unwrap().is_none());
    });
}
