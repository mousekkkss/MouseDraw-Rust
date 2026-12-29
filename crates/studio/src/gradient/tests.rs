use super::*;
use mousedraw_canvas::{Document,Editor};
use std::time::Instant;
fn packet(id:u64,source:Source,phase:Phase,p:Pos2)->Pointer{
    Pointer{id,source,phase,x:p.x,y:p.y,pressure:0.78,tilt_x:0.,tilt_y:0.,azimuth:0.,buttons:1,time_us:8300}
}
fn pen(phase:Phase,p:Pos2)->Pointer{packet(3,Source::Pen,phase,p)}
fn desk()->Desk{
    let mut d=Desk::new(Default::default(),false,None);
    d.size=[900,650];
    d.editor=Editor::new(Document::new(96,64,Depth::Sixteen).unwrap());
    d.view=crate::View::new([96,64]);
    d.view.layout(Rect::from_min_size(Pos2::ZERO,vec2(900.,650.)));
    d.view.zoom=4.;d.view.fitted=false;
    d.tick_selection();
    assert!(d.gradient_command(270));
    d
}
fn wait(d:&mut Desk){
    let until=Instant::now()+Duration::from_secs(12);
    loop{
        d.now+=0.03;d.tick_edits();d.tick_gradient();
        if !d.edits.busy()&&!d.gradient.busy()&&!d.gradient.overlay.active(){break;}
        assert!(Instant::now()<until,"{}",d.message);
        std::thread::sleep(Duration::from_millis(1));
    }
}
impl Desk{
    pub(crate) fn gradient_example(&mut self,name:&str){
        self.color=[157,21,38];self.background=[255;3];
        if name=="gradient-canvas"{
            self.gradient.settings.layer=true;
            self.gradient.settings.kind=Kind::Radial;
            self.gradient.settings.ramp=Arc::new(fill::preset::builtins().into_iter().find(|r|r.name=="晚霞").unwrap());
            self.gradient_command(270);
            let a=self.view.screen(pos2(715.,405.));let b=self.view.screen(pos2(1540.,530.));
            assert!(self.gradient_pointer(pen(Phase::Down,a),a));
            assert!(self.gradient_pointer(pen(Phase::Move,b),b));
            return;
        }
        let code=match name{"gradient-solid"=>100,"gradient-pattern"=>101,_=>105};
        assert!(self.run_command(code));
        self.gradient.panel.as_mut().unwrap().demo(name);
    }
}
impl Gradient{
    pub(crate) fn preview_ready(&self)->Result<bool>{
        if let Some(p)=&self.panel{return p.ready();}
        if !self.overlay.error.is_empty(){return Err(self.overlay.error.clone());}
        Ok(!self.overlay.active()&&self.overlay.image.is_some())
    }
}
#[test]
fn rotated_mirrored_view_coalesces_moves_and_commits_one_full_resolution_layer(){
    let mut d=desk();
    d.view.mirror=true;d.view.radians=0.48;
    let a=d.view.screen(pos2(13.,24.));let b=d.view.screen(pos2(75.,37.));
    let rev=d.editor.revision();d.gradient.settings.layer=true;
    assert!(d.gradient_pointer(pen(Phase::Down,a),a));
    for i in 1..=96{
        let at=a+(b-a)*(i as f32/96.);
        assert!(d.gradient_pointer(pen(Phase::Move,at),at));
        assert!(!d.gradient.overlay.active());
    }
    wait(&mut d);
    assert!(d.gradient.overlay.image.is_some(),"{}",d.gradient.overlay.error);
    assert_eq!(d.editor.revision(),rev);
    assert!(d.gradient_pointer(pen(Phase::Up,b),b));wait(&mut d);
    assert_eq!(d.editor.doc().layers.len(),2,"{}",d.message);
    let spec=fill::open(d.editor.doc().active_layer()).unwrap();
    assert!(spec.start.distance([13.,24.].into())<0.001&&spec.end.distance([75.,37.].into())<0.001);
    assert!(d.gradient.overlay.image.is_none());
    assert!(d.editor.undo());assert_eq!(d.editor.revision(),rev);
    assert!(!d.editor.can_undo());
}
#[test]
fn moving_a_handle_does_not_create_another_layer_and_cancel_keeps_its_old_range(){
    let mut d=desk();
    d.gradient.settings.layer=true;
    let a=d.view.screen(pos2(9.,16.));let b=d.view.screen(pos2(64.,31.));let c=d.view.screen(pos2(77.,20.));
    d.gradient_pointer(pen(Phase::Down,a),a);d.gradient_pointer(pen(Phase::Up,b),b);wait(&mut d);
    let rev=d.editor.revision();
    for end in [Phase::Cancel,Phase::Up]{
        assert!(d.gradient_pointer(pen(Phase::Down,b),b));
        assert!(d.gradient_pointer(pen(Phase::Move,c),c));
        assert!(d.gradient_pointer(pen(end,c),c));wait(&mut d);
        assert_eq!(d.editor.doc().layers.len(),2);
        let q=fill::open(d.editor.doc().active_layer()).unwrap();
        let dest=if end==Phase::Cancel{b}else{c};
        assert!(d.view.screen(display(q.end)).distance(dest)<0.001);
        if end==Phase::Cancel{assert_eq!(d.editor.revision(),rev);}
    }
    assert!(d.editor.undo());assert_eq!(d.editor.revision(),rev);
}
#[test]
fn touch_pair_takes_over_the_drag_without_a_gradient_or_an_ink_mark(){
    let mut d=desk();
    let a=d.view.rect.center();let b=a+vec2(51.,25.);let rev=d.editor.revision();
    for (id,phase,pos)in [(1,Phase::Down,a),(1,Phase::Move,b),(2,Phase::Down,a-vec2(84.,0.))]{
        assert!(d.gradient_pointer(packet(id,Source::Finger,phase,pos),pos));
    }
    assert!(!d.gradient.captured()&&!d.gradient.overlay.active());
    assert!(d.input.gesture.active());
    assert_eq!(d.editor.revision(),rev);assert_eq!(d.editor.doc().stored_tiles(),0);
}
#[test]
fn a_closed_or_stale_panel_cannot_publish_pixels(){
    let mut d=desk();
    assert!(d.gradient_command(105));
    let mut p=d.gradient.panel.take().unwrap();
    for i in 1..=97{p.change(&d,i as f64/100.,true);}
    p.change(&d,0.98,false);d.gradient.panel=Some(p);
    assert!(d.gradient_history(false));
    assert_eq!(d.gradient.panel.as_ref().unwrap().value.recipe.spec.ramp.colors[0].stop.at,0.);
    assert!(d.gradient_history(true));
    assert_eq!(d.gradient.panel.as_ref().unwrap().value.recipe.spec.ramp.colors[0].stop.at,0.98);
    assert!(d.gradient_cancel());assert!(!d.editor.can_undo());
    assert!(d.gradient_command(101));d.tick_gradient();d.editor.add_layer().unwrap();d.tick_gradient();
    assert!(!d.gradient.modal());assert_eq!(d.editor.doc().stored_tiles(),0);
}
#[test]
fn stop_motion_crosses_adjacent_stops_and_reverses_the_custom_curve(){
    let d=desk();
    let mut r=Ramp::default();
    let mut t=Track::Color.insert(&mut r,0.26,None,&d).unwrap();
    let _=Track::Color.insert(&mut r,0.45,None,&d).unwrap();
    t.move_to(&mut r,0.79);assert_eq!(t.i,2);
    t.mid=true;t.move_to(&mut r,0.86);assert!((t.at(&r)-0.86).abs()<1e-8);
    t.stop_mut(&mut r).curve.push([0.31,0.8].into());
    let orig=r.sampler().unwrap();
    stops::invert(&mut r);let inverted=r.sampler().unwrap();
    for i in 0..=300{
        let t=i as f64/300.;
        for (a,b)in orig.color(t).into_iter().zip(inverted.color(1.-t)){assert!(a.abs_diff(b)<=1);}
    }
}
#[test]
fn full_size_and_compact_dialogs_keep_their_actions_on_screen(){
    let mut d=desk();
    let mut tick=0;
    for code in [100,101,104,105]{
        assert!(d.gradient_command(code));
        for size in [[1280,800],[800,500],[805,1200],[360,720],[760,374]]{
            d.size=size;
            for _ in 0..4{tick+=16;let _=d.run(Duration::from_millis(tick));}
            let [outer,head,panel,footer]=d.gradient.panel.as_ref().unwrap().bounds;
            assert!(d.context.screen_rect().expand(1.).contains_rect(outer),"{code} {size:?} {outer:?}");
            assert!(head.bottom()<=panel.top()&&panel.bottom()<=footer.top()&&panel.is_positive(),"{code} {size:?}");
            assert!(outer.expand(1.).contains_rect(footer)&&footer.height()>=40.);
        }
        assert!(d.gradient_cancel());assert!(!d.editor.can_undo());
    }
}
#[test]
fn space_repositions_a_live_line_alt_copies_a_stop_and_dragging_out_deletes_it(){
    let mut d=desk();d.gradient.settings.layer=true;
    let a=d.view.screen(pos2(15.,22.));let b=a+vec2(215.,0.);
    assert!(d.gradient_pointer(pen(Phase::Down,a),a));
    assert!(d.gradient_pointer(pen(Phase::Move,b),b));
    let delta=vec2(23.,34.);d.input.space=true;
    assert!(d.gradient_pointer(pen(Phase::Move,b+delta),b+delta));
    assert!(d.gradient_pointer(pen(Phase::Up,b+delta),b+delta));d.input.space=false;wait(&mut d);
    let start=a+delta;
    let ramp=|d:&Desk|fill::open(d.editor.doc().active_layer()).unwrap();
    assert!(d.view.screen(display(ramp(&d).start)).distance(start)<0.01);
    let p=start+vec2(0.,20.);
    let dest=p+vec2(48.,0.);
    d.raw.modifiers.alt=true;
    assert!(d.gradient_pointer(pen(Phase::Down,p),p));
    assert!(d.gradient_pointer(pen(Phase::Move,dest),dest));
    assert!(d.gradient_pointer(pen(Phase::Up,dest),dest));d.raw.modifiers.alt=false;wait(&mut d);
    let q=ramp(&d);assert_eq!(q.ramp.colors.len(),3);
    assert_eq!(q.ramp.colors[0].value(),q.ramp.colors[1].value());
    assert!(q.ramp.colors.iter().all(|c|c.link.is_none()));
    assert!(d.gradient_pointer(pen(Phase::Down,dest),dest));
    assert!(d.gradient_pointer(pen(Phase::Up,dest+vec2(0.,77.)),dest+vec2(0.,77.)));
    wait(&mut d);
    assert_eq!(ramp(&d).ramp.colors.len(),2);
    let mid=start+vec2(43.,0.);
    assert!(d.gradient_pointer(pen(Phase::Down,mid),mid));
    assert!(d.gradient_pointer(pen(Phase::Up,mid),mid));wait(&mut d);
    assert_eq!(ramp(&d).ramp.colors.len(),3);
    assert!((ramp(&d).ramp.colors[1].stop.at-0.2).abs()<0.0001);
    assert_eq!(d.editor.doc().layers.len(),2);
}
#[test]
fn proof_gesture_follows_centroid_across_contact_changes_and_undoes_once(){
    let mut d=desk();
    assert!(d.gradient_command(101));
    for i in 1..=5{let _=d.run(Duration::from_millis(i*16));}
    let panel=|d:&Desk|d.gradient.panel.as_ref().unwrap().value.recipe.spec.clone();
    let initial=panel(&d);
    let r=d.gradient.panel.as_ref().unwrap().proof_rect();
    let scale=r.width()/96.;
    let c=r.center();
    let map=|d:&mut Desk,id,phase,p:Pos2|{
        let xy=pos2(p.x*d.ppp,p.y*d.ppp);
        d.pointer(packet(id,Source::Finger,phase,xy));
        assert!(d.input.ui.is_none());
    };
    map(&mut d,41,Phase::Down,c-vec2(22.,0.));
    map(&mut d,78,Phase::Down,c+vec2(22.,0.));
    map(&mut d,78,Phase::Move,c+vec2(0.,44.));
    map(&mut d,41,Phase::Move,c-vec2(0.,44.));
    let _=d.run(Duration::from_millis(96));
    let turn=panel(&d);
    let pivot=Point{x:48.,y:32.};
    let uv=initial.uv(pivot).unwrap();
    assert!(turn.location(uv[0],uv[1]).distance(pivot)<0.001);
    assert!((turn.start.distance(turn.end)-2.*initial.start.distance(initial.end)).abs()<0.001);
    assert!((turn.angle()+90.).abs()<0.001);
    map(&mut d,41,Phase::Up,c-vec2(0.,44.));
    let shift=vec2(13.,-7.);
    map(&mut d,78,Phase::Move,c+vec2(0.,44.)+shift);
    let _=d.run(Duration::from_millis(112));
    let moved=panel(&d);
    let delta=shift/scale;
    assert!(moved.start.distance(turn.start.translated(delta.x as f64,delta.y as f64))<0.001);
    assert_eq!(d.gradient.panel.as_ref().unwrap().undo_len(),0);
    map(&mut d,78,Phase::Up,c+vec2(0.,44.)+shift);
    let _=d.run(Duration::from_millis(128));
    assert_eq!(d.gradient.panel.as_ref().unwrap().undo_len(),1);
    assert!(d.gradient_history(false));assert!(panel(&d)==initial);
    assert!(d.gradient_history(true));assert!(panel(&d)==moved);
    for blur in [false,true]{
        map(&mut d,89,Phase::Down,c);
        map(&mut d,89,Phase::Move,c+shift);
        assert!(panel(&d)!=moved);
        if blur{d.interrupt();}else{map(&mut d,89,Phase::Cancel,c+shift);}
        assert!(panel(&d)==moved);
    }
    assert!(!d.editor.can_undo());
}
