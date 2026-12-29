use super::*;
use mousedraw_canvas::{Depth,Selection};

fn at(x:f64,y:f64)->Point{Point::new(x,y)}
fn ruler(kind:Kind)->Rulers{
    let mut s=Rulers::default();
    s.add(Ruler::new(kind,[200,100])).unwrap();s
}

#[test]
fn physical_units_and_layout_respect_margin_gap_and_locked_guides(){
    assert!((Unit::Mm.pixels(300.,1.)*25.4-300.).abs()<1e-10);
    assert_eq!(Unit::Percent.pixels(72.,400.),4.);
    let mut old=Book::default();
    old.insert(Line{locked:true,at:8.,..Default::default()}).unwrap();
    old.insert(Line{at:3.,..Default::default()}).unwrap();
    let bounds=Bounds::new(Point::ZERO,at(100.,80.));
    let mut settings=Layout{margins:true,before:[8.,10.],after:[8.,10.],count:[2,0],gap:[4.,0.],replace:true,..Default::default()};
    let next=old.with_layout(bounds,&settings).unwrap();
    assert_eq!(next.items.len(),6);
    assert!(next.items.iter().any(|v|v.at==48.));
    assert!(next.items.iter().any(|v|v.at==52.));
    assert!(next.items.iter().any(|v|v.locked&&v.at==8.));
    settings.gap=[99.,0.];
    assert!(old.with_layout(bounds,&settings).is_err());
    assert_eq!(old.items.len(),2);
}

#[test]
fn disabled_constraints_leave_freehand_untouched(){
    assert!(Rulers::default().begin(at(1.,3.),1.,"layer-1").is_none());
    let mut s=ruler(Kind::Line);
    assert!(s.begin(at(20.,5.),1.,"layer-1").is_none());
    let mut c=s.begin(at(20.,52.),1.,"layer-1").unwrap();
    assert_eq!(c.start(),at(20.,50.));
    assert_eq!(c.update(at(15.,15.),true,|_,_|{}),at(15.,50.));
    s.ordinary=false;assert!(s.begin(at(20.,52.),1.,"layer-1").is_none());
    s.ordinary=true;s.items[0].layer=Some("other".into());
    assert!(s.begin(at(20.,52.),1.,"layer-1").is_none());
    s.snap=false;assert!(s.begin(at(20.,52.),1.,"other").is_none());
}
#[test]
fn curves_preserve_wraparound_and_smooth_intermediate_positions(){
    let s=ruler(Kind::Ellipse);
    let track=s.items[0].basic_track().unwrap();
    let a=track.at(0.97);let b=track.at(0.06);
    let mut c=s.begin(a,0.25,"layer-1").unwrap();
    let mut n=0;let mut last=0.;
    let end=c.update(b,false,|q,f|{assert!(q.x>155.);assert!(f>last&&f<1.);last=f;n+=1;});
    assert!(n>0);assert!((end-b).norm()<0.002);
}
#[test]
fn selection_bounds_layer_edges_and_diagonals_snap_in_document_space(){
    let mut d=Document::new(316,129,Depth::Sixteen).unwrap();
    d.selection=Some(Selection::rectangle(d.dimensions(),[55,18],[100,40]));
    d.active_mut().pixels.row_mut(129,91,316)[0]=[4,2,1,1];
    let t=Targets::collect(&d,&Context::standalone()).unwrap();
    let mut b=Book::default();let s=Snap::default();
    let p=t.snap_point(at(56.,30.),None,&b,&s,0.5);
    assert_eq!(p.point.x,55.);
    let p=t.snap_point(at(127.,92.),None,&b,&s,0.5);
    assert_eq!(p.point.x,129.);
    b.insert(Line{angle:45.,at:100.,..Default::default()}).unwrap();
    let p=t.snap_point(at(72.,70.),None,&b,&s,1.);
    assert!(p.diagonal.is_some());assert!(b.items[0].signed(p.point).abs()<1e-8);
}
#[test]
fn equal_spacing_and_owner_exclusion_do_not_self_snap(){
    let mut t=Targets::default();
    for (id,x) in [(1,0.),(2,61.),(3,120.)]{
        t.add(Bounds::new(at(x,15.),at(x+30.,35.)),Anchor::Layer,id);
    }
    t.sort();
    let result=t.align(Bounds::new(at(61.,15.),at(91.,35.)),2,&Book::default(),&Snap::default(),1.);
    assert_eq!(result.point.x,60.);assert_eq!(result.rails[0].unwrap().kind,Anchor::Space);
}
#[test]
fn direction_choice_locks_until_stylus_returns_to_origin(){
    let s=ruler(Kind::Perspective1);
    let a=at(100.,80.);let mut c=s.begin(a,1.,"layer-1").unwrap();
    let b=c.update(at(150.,81.),false,|_,_|{});
    assert!((b-at(150.,80.)).norm()<0.01);
    let v=c.update(at(107.,21.),false,|_,_|{});assert_eq!(v.y,80.);
    c.update(a,false,|_,_|{});
    let v=c.update(at(104.,18.),false,|_,_|{});assert!((v.x-100.).abs()<1e-6);
}
#[test]
fn every_ruler_draws_finite_geometry_and_roundtrips(){
    let mut s=State::default();
    let mut d=Document::new(200,100,Depth::Sixteen).unwrap();
    for kind in Kind::ALL{
        let r=Ruler::new(kind,d.dimensions());
        let draw=r.drawing(Bounds::new(Point::ZERO,at(200.,100.)),0.5);
        assert!(!draw.strokes.is_empty(),"{kind:?}");
        assert!(draw.strokes.iter().flatten().all(|p|p.valid()));
        s.rulers.add(r).unwrap();
    }
    s.save(&mut d).unwrap();
    let loaded=State::load(&d).unwrap();
    assert_eq!(loaded.rulers.items.len(),15);
}
#[test]
fn transform_preserves_extensions_and_layer_local_scope(){
    let mut d=Document::new(100,80,Depth::Sixteen).unwrap();
    d.metadata.insert(ROOT.into(),r#"{"extra":{"future":{"id":4}}}"#.into());
    let mut s=State{rulers:ruler(Kind::Line),..Default::default()};
    s.guides.insert(Line{at:10.,..Default::default()}).unwrap();
    s.rulers.items[0].layer=Some(layer_name(&d,d.active));
    s.save(&mut d).unwrap();
    let id=d.active;
    transform(&mut d,Some(&[id]),|[x,y]|[x+10.,y]).unwrap();
    let mut q=State::load(&d).unwrap();
    assert_eq!(q.guides.items[0].at,10.);
    assert_eq!(q.rulers.items[0].points[0].x,s.rulers.items[0].points[0].x+10.);
    transform(&mut d,None,|[x,y]|[80.-y,x]).unwrap();
    q=State::load(&d).unwrap();
    assert_eq!(q.guides.items[0].axis,Axis::Y);
    assert_eq!(q.guides.items[0].at,10.);
    assert_eq!(serde_json::from_str::<Value>(&d.metadata[ROOT]).unwrap()["extra"]["future"]["id"],4);
    let original=d.metadata.clone();
    assert!(transform(&mut d,None,|_|[f64::NAN;2]).is_err());
    assert_eq!(d.metadata,original);
}
