use super::*;
use mousedraw_canvas::{Depth,Editor,Selection};
use std::time::Duration;

fn studio()->Desk{
    let mut d=Desk::new(Default::default(),false,None);
    d.size=[800,580];
    d.editor=Editor::new(Document::new(258,146,Depth::Sixteen).unwrap());
    d.view=View::new([258,146]);
    d.view.layout(Rect::from_min_size(pos2(27.,40.),vec2(725.,471.)));
    d.view.zoom=2.;d.view.fitted=false;d.tick_guides();d
}
fn sample(phase:Phase,at:Pos2)->Pointer{
    Pointer{phase,source:Source::Pen,id:11,x:at.x,y:at.y,pressure:0.72,tilt_x:0.14,tilt_y:0.22,azimuth:0.5,buttons:1,time_us:1200}
}
#[test]
fn drags_belong_to_rulers_and_undo_restores_the_metadata(){
    let mut d=studio();d.rulers=true;
    let r=d.view.rect;
    let begin=pos2(r.center().x,r.top()-8.);
    let end=d.view.screen(pos2(70.,55.));
    let rev=d.editor.revision();
    assert!(d.guides_pointer(sample(Phase::Down,begin),begin));
    assert!(d.guides_captured());
    assert!(d.guides_pointer(sample(Phase::Move,end),end));
    assert_eq!(d.editor.revision(),rev);
    assert!(d.guides_pointer(sample(Phase::Cancel,end),end));
    assert_eq!(d.editor.revision(),rev);
    assert!(d.guides_pointer(sample(Phase::Down,begin),begin));
    assert!(d.guides_pointer(sample(Phase::Up,end),end));
    let line=&d.aids.state.guides.items[0];
    assert_eq!(line.axis,Axis::Y);
    assert!((line.at-55.).abs()<1e-6);
    assert!(d.editor.undo());d.tick_guides();
    assert!(d.aids.state.guides.items.is_empty());
}
#[test]
fn grid_and_smart_align_do_not_move_freehand_samples(){
    let mut d=studio();
    d.aids.prefs.snaps.grid=true;
    let q=pos2(63.,65.);let at=d.view.screen(q);let p=sample(Phase::Down,at);
    let raw=d.point(p,at);
    let a=d.guided_ink(p,at);
    assert_eq!([a.x,a.y,a.pressure,a.azimuth],[raw.x,raw.y,raw.pressure,raw.azimuth]);
    assert_eq!(d.snap_layout(q,None),pos2(64.,64.));
    d.raw.modifiers.ctrl=true;
    assert_eq!(d.snap_layout(q,None),q);
    d.raw.modifiers.ctrl=false;
    let mut state=d.aids.state.clone();
    let mut line=Ruler::new(Kind::Line,d.editor.doc().dimensions());
    line.points=vec![Point::new(0.,60.),Point::new(101.,60.)];
    state.rulers.add(line).unwrap();
    d.save_guides(state,"测试直尺").unwrap();
    let b=d.guided_ink(p,at);
    assert_eq!([b.x,b.y],[63.,60.]);
    d.guides_interrupt();
    d.guides_command(231);
    let c=d.guided_ink(p,at);
    assert_eq!([c.x,c.y],[63.,65.]);
}
#[test]
fn large_and_small_guide_dialogs_cancel_without_editing(){
    let mut d=studio();
    for (code,size) in [(225,[991,540]),(226,[399,750]),(227,[998,540]),(228,[386,732]),(229,[399,477]),(230,[1100,710])]{
        d.size=size;
        let rev=d.editor.revision();
        let prefs=d.aids.preferences().clone();
        assert!(d.guides_command(code));
        if code==230{
            let dialog=d.aids.dialog.as_mut().unwrap();
            dialog.state.rulers.add(Ruler::new(Kind::Perspective3,[258,146])).unwrap();
        }
        for i in 1..=2{let _=d.run(Duration::from_millis(u64::from(code)*100+i*17));}
        assert!(d.aids.modal());assert!(d.guides_cancel());
        assert_eq!(d.aids.preferences(),&prefs);
        assert_eq!(d.editor.revision(),rev);
    }
}
#[test]
fn selection_guides_preserve_locked_lines_and_ignore_empty_selection(){
    let mut d=studio();let rev=d.editor.revision();
    assert!(d.guides_command(224));assert_eq!(d.editor.revision(),rev);
    let size=d.editor.doc().dimensions();
    d.editor.edit("选区",|v|{v.selection=Some(Selection::rectangle(size,[10,11],[41,67]));Ok(())}).unwrap();
    d.guides_command(224);
    let mut s=d.aids.state.clone();
    assert_eq!(s.guides.items.len(),4);
    s.guides.items[0].locked=true;
    d.save_guides(s,"锁定参考线").unwrap();
    d.guides_command(223);
    assert_eq!(d.aids.state.guides.items.len(),1);
    assert!(d.aids.state.guides.items[0].locked);
}
#[test]
fn tilted_symmetry_uses_paper_space_and_rulers_follow_rotation(){
    let mut d=studio();let mut brush=Brush::default();
    d.view.radians=std::f32::consts::FRAC_PI_2;
    d.view.mirror=true;
    d.aids.prefs.symmetry_origin=Some([0.25,0.5]);
    d.aids.prefs.angle=45.;
    d.guide_brush(&mut brush);
    assert_eq!(brush.symmetry_center,Some([64.5,73.]));
    assert!((brush.symmetry_angle-std::f32::consts::FRAC_PI_4).abs()<1e-6);
    assert_eq!(input::scale_axis(&d.view,true),Axis::Y);assert_eq!(input::scale_axis(&d.view,false),Axis::X);
}
#[test]
fn inserted_curve_samples_keep_pressure_cadence_and_azimuth_continuous(){
    let d=studio();let at=d.view.rect.center();
    let mut a=d.point(sample(Phase::Down,at),at);
    a.pressure=0.2;a.azimuth=179f32.to_radians();
    let b=InkPoint{azimuth:(-179f32).to_radians(),pressure:1.,time_us:a.time_us+60,..a};
    let mid=input::between(a,b,Point::new(41.,42.),0.5);
    assert_eq!(mid.time_us,a.time_us+30);assert!((mid.pressure-0.6).abs()<1e-6);
    assert!((mid.azimuth-std::f32::consts::PI).abs()<1e-5);
}
