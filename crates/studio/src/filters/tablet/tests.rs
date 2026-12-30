use super::*;
use mousedraw_workset::Context as Task;
impl Desk{
    pub(crate) fn tablet_fx_example(&mut self,mode:u8){
        self.creative_example(0);
        let canvas=browse::sample().unwrap();
        self.editor.edit("合成测试图",|doc|{*doc=canvas;Ok(())}).unwrap();
        self.view=View::new(self.editor.doc().dimensions());
        let code=match mode{0|2=>319,1=>79,_=>84};
        assert!(self.filter_command(code));
        let s=self.filters.panel.as_deref_mut().unwrap();
        let panel=s.tablet.as_deref_mut().unwrap();
        if mode==1{
            let Op::Tone(a)=&mut s.step.op else{panic!()};
            let line=&mut Arc::make_mut(a).curves[1];
            line.insert(1,Knot{input:25000,output:10800});
            line.insert(2,Knot{input:34700,output:49100});
            panel.graph.channel=1;
            panel.graph.point=Some(2);
        }
        if mode==2{
            let r=fx::definition(18).unwrap().defaults(self.color,self.background);
            panel.select(Op::Filter(r),&mut s.step);
        }else if mode>=3&&let Op::Grade(g)=&mut s.step.op{
            g.values[0]=-10.;g.values[4]=38.;
        }
        if mode>=2{
            s.step.focus=Some(fx::Focus{center:[0.41,0.44],inner:0.24,outer:0.42,band:(mode==4).then_some(0.22),invert:mode>=3});
        }
    }
}
fn pencil(phase:Phase)->Pointer{
    Pointer{source:Source::Pen,id:7,phase,x:0.,y:0.,pressure:0.85,buttons:1,time_us:20,tilt_x:0.,tilt_y:0.,azimuth:0.}
}
fn raw(state:&mut Panel,s:&mut Step,v:&mut View,p:Pos2,phase:Phase){
    let l=Layout::new(v.rect,state,s);
    state.event(pencil(phase),p,v,l,s,false);
}
fn view()->View{
    let mut v=View::new([300,225]);
    v.layout(Rect::from_min_size(pos2(15.,28.),vec2(1090.,682.)));
    v
}
#[test]
fn a_drag_records_a_single_channel_edit_and_cancel_never_modifies_ink(){
    let mut d=Desk::new(Default::default(),true,None);
    d.tablet_fx_example(1);
    let before=d.editor.revision();
    let s=d.filters.panel.as_deref_mut().unwrap();
    let mut state=s.tablet.take().unwrap();
    state.graph.channel=4;
    let mut v=view();let r=Layout::new(v.rect,&state,&s.step).graph;
    let start=r.center();
    let end=start+vec2(47.,-28.);
    let original=Setting::current(&s.step);
    for (pos,phase)in [(start,Phase::Down),(end,Phase::Move),(end,Phase::Cancel)]{
        raw(&mut state,&mut s.step,&mut v,pos,phase);
    }
    assert!(Setting::current(&s.step)==original&&state.history.past.is_empty());
    for (pos,phase)in [(start,Phase::Down),(start+vec2(7.,-3.),Phase::Move),(end,Phase::Move),(end,Phase::Up)]{
        raw(&mut state,&mut s.step,&mut v,pos,phase);
    }
    assert_eq!(state.history.past.len(),1);
    assert_eq!(chart::line(&s.step,4).len(),3);
    assert_eq!(chart::line(&s.step,1).len(),4);
    state.history.step(&mut s.step,false);
    assert!(Setting::current(&s.step)==original);
    state.history.step(&mut s.step,true);
    assert_eq!(chart::line(&s.step,4).len(),3);
    assert!(d.cancel_filter());
    assert_eq!(d.editor.revision(),before);
}
#[test]
fn rotated_mirrored_focus_moves_in_image_space_and_returns_as_a_single_undo(){
    let mut d=Desk::new(Default::default(),true,None);
    d.tablet_fx_example(3);
    let s=d.filters.panel.as_deref_mut().unwrap();
    let state=s.tablet.as_deref_mut().unwrap();
    let mut v=view();
    let mid=v.rect.center();
    v.gesture(mid,mid,0.7,0.63);v.mirror=true;
    let at=v.screen(pos2(0.41*v.size.x,0.44*v.size.y));
    let to=v.screen(pos2(0.66*v.size.x,0.32*v.size.y));
    for (p,phase)in [(at,Phase::Down),(to,Phase::Move),(to,Phase::Up)]{raw(state,&mut s.step,&mut v,p,phase);}
    let f=s.step.focus.unwrap();
    assert!((f.center[0]-0.66).abs()<1e-5&&(f.center[1]-0.32).abs()<1e-5);
    let axis=Vec2::angled(-1.6);
    let unit=v.size.y*v.zoom;
    for (r,phase)in [(0.42,Phase::Down),(0.60,Phase::Move),(0.60,Phase::Up)]{
        raw(state,&mut s.step,&mut v,to+axis*unit*r,phase);
    }
    assert!((s.step.focus.unwrap().outer-0.60).abs()<1e-5);
    state.history.step(&mut s.step,false);
    assert_eq!(s.step.focus,Some(f));
    let job=s.job(d.editor.doc()).unwrap().0;
    let before=d.editor.doc().active_layer().pixels.pixel(97,33);
    let prepared=fx::render(d.editor.doc(),&job,32<<20,&Task::standalone()).unwrap();
    d.editor.edit("调色",|doc|prepared.apply(doc)).unwrap();
    assert_ne!(before,d.editor.doc().active_layer().pixels.pixel(97,33));
    assert!(d.editor.undo());
    assert_eq!(before,d.editor.doc().active_layer().pixels.pixel(97,33));
}
#[test]
fn graph_grip_is_not_a_control_point_and_stays_reachable_on_rotation(){
    let mut d=Desk::new(Default::default(),true,None);
    d.tablet_fx_example(1);
    let s=d.filters.panel.as_mut().unwrap();
    let t=s.tablet.as_mut().unwrap();
    let mut v=view();
    let before=Setting::current(&s.step);
    let l=Layout::new(v.rect,t,&s.step);
    let p=l.graph.center_top()-vec2(0.,14.*l.scale);
    let end=p+vec2(3000.,-1300.);
    raw(t,&mut s.step,&mut v,p,Phase::Down);
    raw(t,&mut s.step,&mut v,end,Phase::Up);
    assert!(before==Setting::current(&s.step));
    for size in [vec2(1280.,800.),vec2(384.,720.),vec2(315.,247.),vec2(776.,509.)]{
        let screen=Rect::from_min_size(Pos2::ZERO,size);
        let l=Layout::new(screen,t,&s.step);
        assert!(screen.contains_rect(l.graph)&&screen.contains_rect(l.bar)&&screen.contains_rect(l.history));
        assert!(!l.graph.intersects(l.bar)&&!l.graph.intersects(l.history));
    }
}
#[test]
fn desktop_and_legacy_tablet_keep_the_conventional_adjustment_dialog(){
    for android in [true,false]{
        let mut d=Desk::new(Default::default(),android,None);
        d.gallery.open=false;d.shell.options.creative=false;
        assert!(d.filter_command(79));
        assert!(d.filters.adjust.is_some()&&d.filters.panel.is_none());
        d.cancel_filter();
        d.creative_example(0);
        assert!(d.filter_command(319));
        assert!(d.filters.panel.as_ref().unwrap().tablet.as_ref().unwrap().grid);
        d.cancel_filter();
        assert!(!d.filters.modal());
    }
}
