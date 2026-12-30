use super::*;
use super::super::tests::{desk,settle};
use tx::{add,sub};

impl Desk{
    pub(crate) fn creative_transform_example(&mut self,n:u8){
        self.creative_example(0);
        self.geometry_example(TOOLS[n.min(3)as usize].code());
        let s=self.geometry.session.as_mut().unwrap();
        let [x,y,r,b]=s.frame.rect;
        let w=r-x;let h=b-y;
        match n{
            1=>{
                for uv in [[0.25,0.5],[0.75,0.5],[0.5,0.7]]{
                    let origin=frame::local(uv,s.frame.rect);
                    s.frame.pins.push(tx::Pin{origin,target:origin});
                }
                s.frame.pins[2].target[1]-=h*0.12;
                s.selected=Some(2);
            }
            2=>s.frame.corners[0]=[x+w*0.16,y+h*0.12],
            4=>s.strip.more=true,
            _=>{}
        }
        s.changed(self.now);
    }
}

#[test]
fn strip_matches_tablet_landscape_and_stays_inside_compact_views(){
    let view=Rect::from_min_size(Pos2::ZERO,vec2(720.,450.));
    let l=Layout::new(view);
    assert_eq!(l.strip,Rect::from_min_max(pos2(223.,16.),pos2(497.,54.)));
    for (i,x) in [240.,270.,328.,390.,419.,448.,480.].into_iter().enumerate(){
        assert!((l.cell(i).center().x-x).abs()<=2.);
    }
    for size in [vec2(1280.,800.),vec2(355.,500.),vec2(245.,175.),vec2(500.,130.)]{
        let view=Rect::from_min_size(pos2(11.,16.),size);
        let l=Layout::new(view);
        assert!(view.contains_rect(l.strip)&&view.contains_rect(l.menu));
        for n in 0..4{assert!(l.menu.expand(0.01).contains_rect(l.row(n)));}
    }
}
#[test]
fn basic_has_four_handles_and_distort_exposes_all_four_edges(){
    let b=[14.,16.,182.,103.];
    let mut f=Frame::new(Mode::Free,b);
    let compact=Modifiers{compact:true,..Default::default()};
    assert_eq!(f.hit([98.,16.],4.,compact),Handle::Translate);
    assert_eq!(f.hit([98.,16.],4.,Modifiers::default()),Handle::Scale(1));
    f.switch(Mode::Distort);
    for i in 0..4{
        let edge=tx::mix(f.corners[i],f.corners[(i+1)%4],0.5);
        let hit=f.hit(edge,10.,compact);
        assert_eq!(hit,Handle::Edge(i));
        let delta=[1.5,4.25];
        let next=f.drag(hit,edge,add(edge,delta),compact);
        assert_eq!(next.corners[i],add(f.corners[i],delta));
        assert_eq!(next.corners[(i+1)%4],add(f.corners[(i+1)%4],delta));
        assert_eq!(next.corners[(i+2)%4],f.corners[(i+2)%4]);
        let mirror=f.drag(hit,edge,add(edge,delta),Modifiers{center:true,..compact});
        assert_eq!(mirror.corners[(i+2)%4],sub(f.corners[(i+2)%4],delta));
    }
    assert_eq!(f.drag(Handle::Edge(0),[0.,0.],[0.,95.],Modifiers{center:true,..compact}).mode,Mode::Distort);
    assert_eq!(f.drag(Handle::Edge(0),[0.,0.],[60.,87.],compact),f);
}
#[test]
fn flip_and_rotate_preserve_warped_interior_including_pinned_mesh(){
    for mode in TOOLS{
        let mut f=Frame::new(mode,[0.,0.,150.,104.]);
        match mode{
            Mode::Free=>{f.affine.turn=28.;f.affine.shear=14.;}
            Mode::Puppet=>for p in [[15.,21.],[126.,89.],[134.,24.]]{
                f.pins.push(tx::Pin{origin:p,target:add(p,[p[0]*0.02,3.])});
            }
            Mode::Grid=>f.grid.destination[5][1]+=12.,
            _=>f.corners[2][0]-=32.,
        }
        for flip in [true,false]{
            let origin=f.mesh().unwrap();
            let c=tx::bilinear(f.quad(),[0.5;2]);
            f.orient(flip);
            let dest=f.mesh().unwrap();
            for (old,new) in origin.destination.into_iter().zip(dest.destination){
                let d=sub(old,c);
                let next=if flip{[-d[0],d[1]]}else{frame::axis(d,std::f64::consts::FRAC_PI_4)};
                assert!(frame::len(sub(add(c,next),new))<1e-6,"{mode:?}");
            }
            assert!(f.field().is_ok());
        }
    }
}
#[test]
fn stamp_creates_a_copy_only_after_commit_and_undo_restores_original(){
    let mut d=desk();
    d.creative_example(0);
    assert!(d.run_command(45));settle(&mut d);
    let rev=d.editor.revision();
    let original=d.editor.doc().active_layer().pixels.clone();
    let s=d.geometry.session.as_mut().unwrap();
    s.strip.more=true;
    assert!(d.creative_blocked(d.view.rect.center()));
    assert!(d.geometry_cancel());
    assert!(d.geometry.active()&&!d.transform_dropdown_open());
    let s=d.geometry.session.as_mut().unwrap();
    let before=s.frame.clone();
    s.stamp(d.editor.doc()).unwrap();
    s.remember_with_copy(before,false);
    s.step(false,d.now);
    assert!(!s.options.copy);
    s.step(true,d.now);
    assert!(s.options.copy);
    s.frame.translate([13.,4.]);
    s.changed(d.now);
    assert_eq!(d.editor.revision(),rev);
    assert_eq!(d.editor.doc().layers.len(),1);
    assert!(d.transform_accept());settle(&mut d);
    assert_eq!(d.editor.doc().layers.len(),2,"{}",d.message);
    assert!(d.editor.doc().layers[0].pixels.same(&original));
    assert!(d.editor.undo());
    assert_eq!(d.editor.doc().layers.len(),1);
    assert!(d.editor.doc().active_layer().pixels.same(&original));
}
#[test]
fn projection_and_controls_reuse_one_lattice_until_undo_or_new_target(){
    let mut d=desk();
    d.creative_example(0);
    assert!(d.geometry_command(49));
    settle(&mut d);
    let s=d.geometry.session.as_mut().unwrap();
    let old=s.frame.clone();
    let midpoint=s.mesh().unwrap().destination[456];
    let first=s.mesh().unwrap().destination.as_ptr();
    assert_eq!(first,s.mesh().unwrap().destination.as_ptr());
    s.frame.translate([15.,24.]);
    s.remember(old);
    s.changed(d.now);
    assert!(s.lattice.get().is_none());
    let after=s.mesh().unwrap().destination[456];
    assert!(frame::len(sub(add(midpoint,[15.,24.]),after))<1e-7);
    s.step(false,d.now);
    assert!(s.lattice.get().is_none());
    assert_eq!(s.mesh().unwrap().destination[456],midpoint);
}
#[test]
fn choosing_modes_retains_interior_without_resampling_or_saving_edits(){
    let mut d=desk();
    d.creative_example(0);
    assert!(d.geometry_command(49));settle(&mut d);
    let revision=d.editor.revision();
    let s=d.geometry.session.as_mut().unwrap();
    let rect=s.frame.rect;
    s.frame.grid.destination[5][1]+=15.;
    s.frame.grid.destination[6][0]-=7.;
    s.frame.translate([11.,-6.]);
    s.changed(d.now);
    let first=s.frame.mesh().unwrap();
    for code in [45,50,48,49,45]{
        assert!(d.geometry_command(code));
        let s=d.geometry.session.as_ref().unwrap();
        assert!(s.frame.modified()&&s.frame.carried());
        assert_eq!(s.frame.source_rect(),rect);
        assert_ne!(rect,s.frame.rect);
        assert_eq!(s.frame.mesh().unwrap(),first);
        if code==48{assert_eq!(s.mesh().unwrap().columns,32);}
    }
    let s=d.geometry.session.as_mut().unwrap();
    s.frame.orient(false);
    let rot=s.frame.affine.matrix(s.frame.rect);
    let result=s.frame.mesh().unwrap();
    for (a,b) in first.destination.iter().zip(&result.destination){assert_eq!(rot.map(*a),*b);}
    s.changed(d.now);
    assert!(d.geometry_command(48));
    assert!(d.geometry_history(false));
    assert_eq!(d.geometry.session.as_ref().unwrap().frame.mesh().unwrap(),result);
    assert!(d.geometry_history(true));
    assert_eq!(d.geometry.session.as_ref().unwrap().frame.mesh().unwrap(),result);
    assert!(d.geometry_cancel());
    assert_eq!(d.editor.revision(),revision);
}
#[test]
fn new_pins_reference_the_warped_control_space_and_leave_fixed_anchors_in_place(){
    let mut f=Frame::new(Mode::Grid,[0.,0.,120.,90.]);
    f.grid.destination[5][1]+=18.;
    f.translate([21.,8.]);
    let grid=f.mesh().unwrap();
    f.switch_creative(Mode::Puppet).unwrap();
    let mid=grid.destination[12*37+12];
    let fixed=[grid.destination[0],grid.destination[36],grid.destination[36*37]];
    for v in fixed.into_iter().chain([mid]){
        let Handle::Pin(i)=f.hit(v,0.5,Modifiers::default())else{panic!()};
        assert!(frame::len(sub(f.pins[i].origin,v))<1e-7);
    }
    f.pins[3].target=add(mid,[3.,-9.]);
    let moved=f.mesh().unwrap();
    assert!(frame::len(sub(moved.destination[12*37+12],f.pins[3].target))<1e-7);
    for i in [0,36,36*37]{assert!(frame::len(sub(moved.destination[i],grid.destination[i]))<1e-7);}
    f.switch_creative(Mode::Distort).unwrap();
    assert_eq!(f.mesh().unwrap(),moved);
    f.corners[2][0]-=12.;
    let distorted=f.mesh().unwrap();
    for (p,v) in moved.destination.iter().zip(&distorted.destination){
        assert_eq!(*v,tx::bilinear(f.corners,frame::unit(*p,f.rect)));
    }
}
#[test]
fn a_pure_affine_roundtrip_stays_editable_and_a_collapsed_grid_is_rejected(){
    let rect=[1.,4.,190.,70.];
    let mut f=Frame::new(Mode::Free,rect);
    f.affine.turn=35.;f.affine.size=[-1.4,1.25];
    let q=f.quad();
    for mode in [Mode::Distort,Mode::Grid,Mode::Puppet,Mode::Free]{
        f.switch_creative(mode).unwrap();
        assert!(!f.carried());
        for (a,b) in f.quad().into_iter().zip(q){assert!(frame::len(sub(a,b))<1e-6);}
    }
    assert!(f.field().unwrap().forward().is_some());
    let mut f=Frame::new(Mode::Grid,rect);
    f.grid.destination.fill([25.,30.]);
    let old=f.clone();
    assert!(f.switch_creative(Mode::Free).is_err());
    assert_eq!(old,f);
}

fn touch(d:&mut Desk,source:Source,id:u64,phase:Phase,x:f32){
    let screen=d.view.screen(pos2(x,70.));
    d.now+=0.012;
    let p=Pointer{id,source,phase,x:screen.x,y:screen.y,pressure:0.8,time_us:(d.now*1e6)as u64,
        buttons:1,tilt_x:0.,tilt_y:0.,azimuth:0.};
    assert!(d.geometry_pointer(p,screen));
}
#[test]
fn cross_tool_taps_drag_restarts_and_cancel_never_count_as_a_double_click(){
    let mut d=desk();d.creative_example(0);
    assert!(d.geometry_command(45));settle(&mut d);
    let rev=d.editor.revision();
    for source in [Source::Pen,Source::Finger]{
        touch(&mut d,source,1,Phase::Down,123.);
        touch(&mut d,source,1,Phase::Up,123.);
        assert!(d.geometry.active());
    }
    touch(&mut d,Source::Finger,1,Phase::Down,123.);
    assert!(d.geometry.captured());
    touch(&mut d,Source::Finger,1,Phase::Up,138.);
    touch(&mut d,Source::Finger,1,Phase::Down,123.);
    touch(&mut d,Source::Finger,1,Phase::Up,123.);
    assert!(d.geometry.active());
    touch(&mut d,Source::Finger,1,Phase::Down,123.);
    touch(&mut d,Source::Finger,1,Phase::Cancel,123.);
    assert!(d.geometry.active());
    for _ in 0..2{
        touch(&mut d,Source::Finger,1,Phase::Down,123.);
        assert!(d.geometry.captured());
        assert_eq!(d.editor.revision(),rev);
        touch(&mut d,Source::Finger,1,Phase::Up,123.);
    }
    settle(&mut d);
    assert!(!d.geometry.active(),"{}",d.message);
    assert_ne!(d.editor.revision(),rev);
}
#[test]
fn pinch_drops_only_the_new_provisional_anchor_and_keeps_a_dragged_one(){
    for moved in [false,true]{
        let mut d=desk();d.creative_example(0);
        assert!(d.geometry_command(50));settle(&mut d);
        touch(&mut d,Source::Finger,1,Phase::Down,110.);
        let x=if moved{116.}else{110.};
        touch(&mut d,Source::Finger,1,Phase::Move,x);
        touch(&mut d,Source::Finger,2,Phase::Down,155.);
        touch(&mut d,Source::Finger,2,Phase::Up,165.);
        touch(&mut d,Source::Finger,1,Phase::Up,x);
        let s=d.geometry.session.as_ref().unwrap();
        assert!(s.drag.is_none());
        assert_eq!(s.frame.pins.len(),usize::from(moved));
        assert_eq!(s.past.len(),1);
        assert!(d.geometry_history(false));
        let s=d.geometry.session.as_ref().unwrap();
        assert!(s.frame.pins.is_empty()&&!s.frame.modified());
    }
}
