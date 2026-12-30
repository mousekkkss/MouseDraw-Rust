use super::*;
use mousedraw_canvas::{Brush,Depth,Document,Editor};

fn desk(depth:Depth)->Desk{
    let mut d=Desk::new(Default::default(),false,None);
    d.gallery.open=false;
    d.size=[960,648];
    d.ppp=1.5;
    let size=[160,96];
    d.editor=Editor::new(Document::new(size[0],size[1],depth).unwrap());
    d.view=View::new(size);
    d.view.layout(Rect::from_min_size(Pos2::ZERO,vec2(640.,432.)));
    d.view.zoom=3.;
    d.view.fitted=false;
    d.tool=Tool::Brush;
    *d.brush_mut()=Brush{size:4.,hardness:1.,opacity:0.51,pressure_size:false,..Default::default()};
    d
}
fn send(d:&mut Desk,source:Source,phase:Phase,q:Pos2,t:u64){
    let at=d.view.screen(q);
    d.pointer(Pointer{id:4,source,phase,x:at.x*d.ppp,y:at.y*d.ppp,
        pressure:if phase==Phase::Up{0.}else{0.77},
        tilt_x:0.06,tilt_y:0.7,azimuth:0.16,time_us:t,buttons:1});
}
fn drag(d:&mut Desk,a:Pos2,b:Pos2,t:u64){
    send(d,Source::Pen,Phase::Down,a,t);
    send(d,Source::Pen,Phase::Move,b,t+4000);
    send(d,Source::Pen,Phase::Up,b,t+8000);
}
fn tap(d:&mut Desk,c:Control,t:u64){
    let mode=d.drafting.shape().unwrap();
    let grip=d.drafting.grips(&d.view,mode).into_iter().find(|g|g.kind==c).unwrap();
    let q=d.view.document(grip.at);
    assert_eq!(d.drafting.hit(&d.view,mode,grip.at),Some(c));
    drag(d,q,q,t);
}

#[test]
fn native_pen_edits_are_private_reversible_and_recovered_after_switching(){
    let mut d=desk(Depth::Sixteen);
    let revision=d.editor.revision();
    d.drafting_select(Some(Shape::Pen));
    let a=pos2(24.,31.);
    let b=pos2(88.,31.);
    let c=pos2(108.,62.);
    drag(&mut d,a,a,1000);
    drag(&mut d,b,b+vec2(13.,7.),11000);
    drag(&mut d,c,c,21000);
    let draft=&d.drafting.sheet.draft;
    assert_eq!(draft.nodes.len(),3);
    assert!(!draft.nodes[0].smooth&&draft.nodes[1].smooth);
    assert_eq!(draft.nodes[1].handle,Some(vec2(13.,7.)));
    tap(&mut d,Control::Node(0),31000);
    assert!(d.drafting.sheet.draft.nodes[0].smooth);
    drag(&mut d,a,a+vec2(-5.,9.),41000);
    assert_eq!(d.drafting.sheet.draft.nodes[0].at,a+vec2(-5.,9.));
    tap(&mut d,Control::Undo,51000);
    assert_eq!(d.drafting.sheet.draft.nodes[0].at,a);
    tap(&mut d,Control::Redo,61000);
    assert_eq!(d.drafting.sheet.draft.nodes[0].at,a+vec2(-5.,9.));
    assert_eq!(d.editor.revision(),revision);
    assert!(d.drafting_step(false));
    assert_eq!(d.drafting.sheet.draft.nodes[0].at,a);
    tap(&mut d,Control::Close,71000);
    tap(&mut d,Control::Lock,81000);
    assert!(d.drafting.pen_locked());
    let saved=d.drafting.sheet.draft.clone();
    d.drafting_select(Some(Shape::Arc));
    assert_eq!(d.drafting.sheet.draft,Draft::default());
    d.drafting_select(None);
    d.drafting_select(Some(Shape::Pen));
    assert_eq!(d.drafting.sheet.draft,saved);
    tap(&mut d,Control::Done,91000);
    assert!(d.drafting.sheet.draft.anchor().is_none());
    assert!(d.drafting_step(false));
    assert_eq!(d.drafting.sheet.draft,saved);
    assert!(!d.paint.busy());
    assert_eq!(d.editor.revision(),revision);
}

#[test]
fn locked_pen_only_inks_the_local_span_and_does_not_attach_the_next_stroke(){
    let mut d=desk(Depth::Sixteen);
    d.drafting_select(Some(Shape::Pen));
    for (i,q) in [pos2(12.5,32.5),pos2(138.5,32.5)].into_iter().enumerate(){
        drag(&mut d,q,q,1000+i as u64*10000);
    }
    tap(&mut d,Control::Lock,21000);
    send(&mut d,Source::Pen,Phase::Down,pos2(26.5,38.5),31000);
    assert!(d.drafting.following()&&d.input.contact.is_some());
    assert_eq!(d.input.last.unwrap().y,32.5);
    send(&mut d,Source::Pen,Phase::Up,pos2(66.5,43.5),41000);
    assert!(!d.drafting.following());
    drag(&mut d,pos2(94.5,46.5),pos2(120.5,40.5),51000);
    d.finish_ink();
    let pixels=d.editor.doc().current_plane();
    assert!(pixels.pixel(42,32)[3]>0&&pixels.pixel(112,32)[3]>0);
    assert_eq!(pixels.pixel(79,32),[0;4]);
    assert_eq!(pixels.pixel(42,40),[0;4]);
    assert!(d.editor.undo());
    assert_eq!(d.editor.doc().current_plane().pixel(112,32),[0;4]);
    assert!(d.editor.doc().current_plane().pixel(42,32)[3]>0);
}

#[test]
fn projection_preserves_crossed_corners_and_reverse_closed_seams(){
    let path=[pos2(0.,0.),pos2(50.,0.),pos2(50.,50.),pos2(0.,50.),pos2(0.,0.)];
    let (mut t,down)=track::Track::start(&path,true,InkPoint::new(12.,0.,0.2,100),1.).unwrap();
    assert_eq!(down.x,12.);
    let mut mid=Vec::new();
    let end=t.update(InkPoint::new(0.,12.,0.8,1100),|p|mid.push(p));
    assert_eq!((end.x,end.y),(0.,12.));
    assert_eq!(mid.len(),1);
    assert_eq!((mid[0].x,mid[0].y,mid[0].time_us),(0.,0.,600));
    assert!((mid[0].pressure-0.5).abs()<0.00001);
    let _=t.update(InkPoint::new(12.,0.,0.1,1300),|p|mid.push(p));
    assert_eq!(mid.len(),2);
    let vertices=[pos2(0.,0.),pos2(100.,100.),pos2(0.,100.),pos2(100.,0.)];
    let (mut t,_)=track::Track::start(&vertices,false,InkPoint::new(45.,45.,1.,100),1.).unwrap();
    let q=t.update(InkPoint::new(52.,48.,1.,200),|_|panic!("jumped to a distant control"));
    assert!((q.y-q.x).abs()<0.0001);
}

#[test]
fn rotated_side_keeps_opposite_fixed_and_arc_hits_true_midpoint(){
    let b=Block{center:pos2(41.,43.),size:vec2(22.,36.),angle:0.63};
    for i in 0..8{
        let opposite=(i+4)%8;
        let r=b.drag(i,vec2(4.,8.),0.2);
        assert!(r.handle(opposite,0.2).distance(b.handle(opposite,0.2))<0.0001);
    }
    for rise in [-80.,-9.,1.5,18.,50.]{
        let b=Bow{a:pos2(14.,9.),b:pos2(50.,9.),rise};
        let d=Draft{bow:Some(b),..Default::default()};
        let contour=d.points(0.12);
        assert_eq!(contour[0],b.a);
        assert_eq!(contour.last(),Some(&b.b));
        assert_eq!(contour[contour.len()/2],b.mid());
        let center=pos2(32.,9.+(rise*rise-18.*18.)/(2.*rise));
        for p in contour{assert!((p.distance(center)-b.a.distance(center)).abs()<0.0001);}
    }
}

#[test]
fn stamp_then_accept_and_drag_then_accept_are_distinct_transactions(){
    for depth in [Depth::Eight,Depth::Sixteen]{
        let mut d=desk(depth);
        d.drafting_select(Some(Shape::Rectangle));
        drag(&mut d,pos2(21.5,20.5),pos2(62.5,61.5),1000);
        assert!(!d.paint.busy());
        tap(&mut d,Control::Stamp,11000);
        tap(&mut d,Control::Done,21000);
        d.finish_ink();
        assert!(d.drafting.sheet.draft.block.is_none());
        let alpha=d.editor.doc().current_plane().pixel(42,20)[3];
        assert!((30000..36000).contains(&alpha));
        assert!(d.drafting_step(false));
        let center=d.drafting.sheet.draft.block.unwrap().center;
        drag(&mut d,center,center+vec2(67.,0.),31000);
        tap(&mut d,Control::Done,41000);
        d.finish_ink();
        assert_eq!(d.editor.doc().current_plane().pixel(42,20)[3],alpha);
        assert_eq!(d.editor.doc().current_plane().pixel(109,20)[3],alpha);
        assert!(d.editor.undo());
        assert_eq!(d.editor.doc().current_plane().pixel(109,20),[0;4]);
        assert!(d.editor.undo());
        assert!(!d.editor.undo());
    }
}

#[test]
fn line_circle_and_path_edit_different_geometry_without_consuming_finger_pan(){
    let mut d=desk(Depth::Sixteen);
    d.finger_paint=true;
    let a=pos2(45.,35.);
    let b=pos2(98.,35.);
    d.drafting_select(Some(Shape::Line));
    drag(&mut d,a,b,1000);
    let before=d.drafting.sheet.draft.clone();
    send(&mut d,Source::Finger,Phase::Down,b,12000);
    assert!(!d.drafting.captured()&&d.input.gesture.contains(4));
    send(&mut d,Source::Finger,Phase::Move,b+vec2(13.,0.),17000);
    send(&mut d,Source::Finger,Phase::Up,b,23000);
    assert_eq!(d.drafting.sheet.draft,before);
    assert_ne!(d.view.pan,Vec2::ZERO);
    let end=b+vec2(3.,10.);
    drag(&mut d,b,end,31000);
    assert!(d.drafting.sheet.draft.bow.unwrap().b.distance(end)<0.0001);
    d.drafting_select(Some(Shape::Circle));
    drag(&mut d,a,a+vec2(20.,0.),41000);
    drag(&mut d,a,a+vec2(9.,5.),51000);
    let r=d.drafting.sheet.draft.ring.unwrap();
    assert!(r.center.distance(a+vec2(9.,5.))<0.0001);
    assert!((r.center.distance(r.rim)-20.).abs()<0.0001);
    let c=d.drafting.sheet.draft.points(0.1);
    assert_eq!(c.first(),c.last());
    d.drafting_select(Some(Shape::Path));
    drag(&mut d,a,a,61000);
    drag(&mut d,b,b,71000);
    let mid=a.lerp(b,0.5);
    drag(&mut d,mid,mid+vec2(0.,8.),81000);
    let arc=d.drafting.sheet.draft.points(0.1);
    assert!(arc[arc.len()/2].distance(mid+vec2(0.,8.))<0.0001);
    assert!(d.drafting.grips(&d.view,Shape::Path).iter().any(|g|g.kind==Control::Stamp));
    assert!(!d.drafting.pen_locked());
    assert!(!d.paint.busy());
}

#[test]
fn shape_keeps_sensor_extrema_and_cancel_rolls_back_the_entire_drag(){
    let mut d=desk(Depth::Sixteen);
    d.drafting_select(Some(Shape::Arc));
    drag(&mut d,pos2(24.,22.),pos2(103.,22.),1000);
    let before=d.drafting.sheet.draft.clone();
    send(&mut d,Source::Pen,Phase::Down,pos2(63.5,22.),11000);
    send(&mut d,Source::Pen,Phase::Move,pos2(63.5,55.),16000);
    assert_ne!(d.drafting.sheet.draft,before);
    send(&mut d,Source::Pen,Phase::Cancel,pos2(63.5,55.),21000);
    assert_eq!(d.drafting.sheet.draft,before);
    let mut changed=before;
    changed.bow.as_mut().unwrap().rise=11.;
    changed.sensors=vec![InkPoint::new(0.,0.,0.2,1),InkPoint::new(20.,0.,0.99,201),
        InkPoint::new(40.,0.,0.37,401)];
    let samples=stamp::samples(&changed,&changed.points(0.1));
    assert!(samples.windows(2).all(|w|w[0].time_us<=w[1].time_us));
    assert!(samples.iter().any(|p|p.time_us==201&&p.pressure==0.99));
    assert_eq!(samples.last().unwrap().pressure,0.37);
}
