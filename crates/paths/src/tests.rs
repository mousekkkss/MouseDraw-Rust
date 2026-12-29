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
fn legacy_dash_metadata_defaults_to_zero_and_round_trips_signed_values(){
    let mut d=Document::new(64,24,Depth::Sixteen).unwrap();
    let mut line=Curve::polyline("ink",[p(2.,8.),p(62.,8.)],false);
    line.width=4.;
    let mut row=json!({"vector":Paths::single(line),"custom":5});
    row["vector"]["items"][0]["style"]=json!({"dash":"dash","vendor":42});
    d.active_mut().metadata.insert(ROW.into(),row.to_string().into());
    let plain=layer_vector(d.active_layer()).unwrap().unwrap();
    assert_eq!(plain.items[0].style.offset,0.);
    row["vector"]["items"][0]["style"]["offset"]=json!(-0.5);
    d.active_mut().metadata.insert(ROW.into(),row.to_string().into());
    let shifted=layer_vector(d.active_layer()).unwrap().unwrap();
    run(|w|{
        let a=project(&plain,d.dimensions(),w).unwrap();
        let b=project(&shifted,d.dimensions(),w).unwrap();
        assert_eq!(a.pixel(2,8)[3],FULL);
        assert_eq!(b.pixel(2,8)[3],0);
        assert_eq!(b.pixel(4,8)[3],FULL);
    });
    put_layer_vector(d.active_mut(),Some(&shifted)).unwrap();
    let saved:Value=serde_json::from_str(&d.active_layer().metadata[ROW]).unwrap();
    assert_eq!(saved["vector"]["items"][0]["style"]["offset"],-0.5);
    assert_eq!(saved["vector"]["items"][0]["style"]["vendor"],42);
    assert_eq!(saved["custom"],5);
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
        let (plane,base)=vector_mask::get(&d,id).unwrap();
        assert_eq!(base,32767);
        assert_eq!(plane.pixel(18,4)[3],FULL);
        assert_eq!(plane.pixel(9,4)[3],32767);
        assert_eq!(vector_mask::weight(&d,d.active_layer(),18,4),23647);
        assert_eq!(vector_mask::weight(&d,d.active_layer(),9,4),mul(23647,32767));
        assert_eq!(d.active_layer().mask_default,23647);
        set_mask(&mut d,id,None,w).unwrap();
        assert!(vector_mask::get(&d,id).is_none());assert!(layer_mask(d.active_layer()).unwrap().is_none());
    });
}

#[test]
fn unknown_records_and_hidden_handle_data_survive_transform(){
    let mut d=Document::new(16,24,Depth::Sixteen).unwrap();
    transform(&mut d,None,|p|p).unwrap();
    assert!(d.metadata.is_empty());
    let raw=r#"{"extra":{"future":7,"workPath":{"unknown":true}}}"#;
    d.metadata.insert(ROOT.into(),raw.into());
    transform(&mut d,None,|[x,y]|[x+5.,y]).unwrap();
    assert_eq!(&*d.metadata[ROOT],raw);
    let c=rect("line",p(1.,0.),p(7.,2.));
    let mut fields=json!({"vector":Paths::single(c),"secretExtension":[1,2,3]});
    fields["vector"]["items"][0]["nodes"][0]["enter"]["future"]=json!("extension");
    d.active_mut().metadata.insert(ROW.into(),fields.to_string().into());
    transform(&mut d,None,|[x,y]|[x+7.,y]).unwrap();
    let v:Value=serde_json::from_str(&d.active_layer().metadata[ROW]).unwrap();
    assert_eq!(v["secretExtension"],json!([1,2,3]));
    assert_eq!(v["vector"]["items"][0]["nodes"][0]["enter"]["future"],"extension");
    assert_eq!(v["vector"]["items"][0]["nodes"][0]["x"],8.);
}

#[test]
fn clipping_makes_real_editable_contours_and_holes(){
    run(|w|{
        let a=Paths::single(rect("plate",p(2.,2.),p(12.,9.)));
        let b=Paths::single(rect("hole",p(4.,4.),p(6.,7.)));
        let result=merge(&[a,b],Op::Subtract,0.05,w).unwrap();
        assert_eq!(result.items.len(),2);
        assert!(result.items.iter().all(|c|c.closed&&c.shape.is_none()));
        let s=coverage(&result,[16,11],true,w).unwrap();
        assert_eq!(s.value(5,6),0);assert_eq!(s.value(9,6),FULL);
    });
}

#[test]
fn csh_and_svg_roundtrip_local_graphics(){
    use presets::*;
    let rows=builtins();
    assert!(rows.len()>=10);
    let csh=export(&rows,Format::Csh).unwrap();
    let back=import("export.csh",&csh).unwrap();
    assert_eq!(rows.len(),back.len());
    for (a,b) in rows.iter().zip(&back){
        assert_eq!(a.name,b.name);
        assert_eq!(a.vector.items[0].nodes.len(),b.vector.items[0].nodes.len());
        for (x,y) in a.vector.items[0].nodes.iter().zip(&b.vector.items[0].nodes){
            assert!((x.exit-y.exit).norm()<1e-4);
        }
    }
    let file=export(&rows[0..1],Format::Svg).unwrap();
    let loaded=import("shape.svg",&file).unwrap();
    assert_eq!(loaded[0].vector.items[0].nodes.len(),rows[0].vector.items[0].nodes.len());
    let mut damaged=csh.clone();damaged[12..16].fill(255);
    assert!(import("bad.csh",&damaged).is_err());
    assert!(import("bad.csh",&csh[..csh.len()-9]).is_err());
    assert!(import("bad.csh",&[0;2]).is_err());
}
#[test]
fn svg_mixed_commands_inherited_transform_and_rejected_references(){
    let shape=br##"<svg><g transform="translate(4 3) scale(2)" fill="#133357"><path d="M1 0 q2 2 3 0 h6 v5 h-9Z"/></g></svg>"##;
    let p=presets::import("shape.svg",shape).unwrap();
    let c=&p[0].vector.items[0];
    assert_eq!(c.fill,"#133357");
    assert!((p[0].width-18.).abs()<0.001);
    assert_ne!(c.nodes[0].exit,c.nodes[0].at);
    for item in [r#"<svg><image href="https://invalid.example/image.png"/></svg>"#,
        r#"<svg><g onclick="bad()"><rect width="3" height="2"/></g></svg>"#,
        r#"<svg><script>ignored</script></svg>"#,r#"<svg><path d="M 1 2L 3"/></svg>"#,
        r#"<!DOCTYPE svg [<!ENTITY x "x">]><svg><rect width="10" height="10"/></svg>"#]{
        assert!(presets::import("bad.svg",item.as_bytes()).is_err());
    }
}
#[test]
fn custom_library_removes_embedded_opaque_materials_and_rekeys_collisions(){
    use presets::*;
    let mut p=builtins().pop().unwrap();
    p.vector.rest.insert("tips".into(),json!("test-only-attachment"));
    p.vector.items[0].rest.insert("trace".into(),json!("test-only-attachment"));
    let mut l=Library::default();
    l.extend(vec![p.clone(),p]).unwrap();
    assert_ne!(l.rows[0].id,l.rows[1].id);
    let blob=l.encode().unwrap();
    assert!(!std::str::from_utf8(&blob).unwrap().contains("test-only-attachment"));
    assert_eq!(Library::decode(&blob).unwrap().rows.len(),2);
}
#[test]
fn variable_width_tracks_the_interior_pressure_peak(){
    run(|w|{
        let mut c=Curve::polyline("pressure",[p(3.,9.),p(30.,9.),p(57.,9.)],false);
        c.width=12.;
        c.rest.insert("mousedrawWidth".into(),json!([0.1,1.,0.1]));
        let v=Paths{items:vec![c],ink:true,..Default::default()};
        let out=project(&v,[60,20],w).unwrap();
        assert_eq!(out.pixel(30,5)[3],65535);
        assert_eq!(out.pixel(6,5)[3],0);
        assert_eq!(out.pixel(54,5)[3],0);
    });
}
