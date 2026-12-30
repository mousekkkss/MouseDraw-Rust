use super::*;
use crate::geometry::tests::{desk,settle};
use egui::Modifiers;
use std::time::Instant;

fn input(page:&mut Page,id:u64,source:Source,phase:Phase,at:Pos2){
    let p=Pointer{id,source,phase,x:at.x,y:at.y,pressure:0.8,tilt_x:0.,tilt_y:0.,azimuth:0.,time_us:100,buttons:1};
    assert!(page.pointer(p,at,Modifiers::default(),false,false));
}
fn board(code:u16)->Page{
    let d=desk();
    let mut v=Page::new(&d,code);
    v.view=d.view;v.fit=false;v.snap=false;v
}
#[test]
fn crop_drag_uses_inverse_mirrored_rotated_view_and_cancels_locally(){
    for source in [Source::Pen,Source::Mouse,Source::Finger]{
        let mut v=board(62);
        let raw=v.m;
        let from=v.view.screen(pos2(0.,0.));
        let end=v.view.screen(pos2(45.,32.));
        input(&mut v,2,source,Phase::Down,from);
        input(&mut v,2,source,Phase::Move,end);
        assert_eq!(v.m.rect,[45.,32.,264.,142.]);
        input(&mut v,2,source,Phase::Cancel,end);
        assert_eq!(v.m,raw);assert!(v.past.is_empty());
        input(&mut v,2,source,Phase::Down,from);
        input(&mut v,2,source,Phase::Up,end);
        let result=v.m;
        v.history(false);assert_eq!(v.m,raw);
        v.history(true);assert_eq!(v.m,result);
        assert_eq!(result.result(),[219,110]);
    }
}
#[test]
fn second_finger_reverts_unconfirmed_drag_and_moves_the_camera(){
    let mut page=board(63);let original=page.m;
    let start=page.view.screen(pos2(0.,0.));
    let at=start+vec2(-30.,40.);
    let other=page.view.screen(pos2(145.,72.));
    let zoom=page.view.zoom;
    input(&mut page,1,Source::Finger,Phase::Down,start);
    input(&mut page,1,Source::Finger,Phase::Move,at);
    assert_ne!(page.m,original);
    input(&mut page,2,Source::Finger,Phase::Down,other);
    let near=other.lerp(at,0.5);
    input(&mut page,2,Source::Finger,Phase::Up,near);
    input(&mut page,1,Source::Finger,Phase::Up,at);
    assert_eq!(page.m,original);assert!(page.past.is_empty());
    assert!((page.view.zoom-zoom*0.5).abs()<1e-4);
}
#[test]
fn nine_canvas_anchors_and_fractional_units_obey_the_document_scale(){
    for y in 0..3{for x in 0..3{
        let mut page=board(61);
        let m=&mut page.m;
        m.anchor=Some([x as f64/2.,y as f64/2.]);
        m.set_dimensions(0,464.,false);m.set_dimensions(1,302.,false);
        assert_eq!(m.rect[0],-100.*x as f64);assert_eq!(m.rect[1],-80.*y as f64);
        m.dpi=254.;m.unit=1;
        assert!((m.unit_scale(0)-10.).abs()<1e-6);
        m.unit=4;assert_eq!(m.unit_scale(1),1.42);
        assert_eq!(m.plan([0;3],[255;3]).output,[464,302]);
    }}
}
#[test]
fn straightening_a_line_and_locking_ratio_preserve_the_source_extent(){
    let mut page=board(64);
    let a=page.view.screen(pos2(33.,25.));let b=page.view.screen(pos2(233.,45.));
    input(&mut page,1,Source::Pen,Phase::Down,a);
    input(&mut page,1,Source::Pen,Phase::Up,b);
    assert!((page.m.angle-0.1f64.atan().to_degrees()).abs()<0.001);
    page.m.select_ratio(2);
    let [w,h]=page.m.result();assert_eq!(w,h);
    for [x,y] in page.m.crop_quad(){
        assert!((-1e-5..=264.00001).contains(&x)&&(-1e-5..=142.00001).contains(&y));
    }
}
#[test]
fn cancellation_and_reveal_preserve_the_old_canvas_and_editor_undo(){
    let mut d=desk();
    let camera=d.view;let old=d.editor.doc().active_layer().pixels.clone();
    for code in [60,61,62,63,64,65,268]{
        assert!(d.run_command(code));assert!(d.geometry.page_open());
        assert!(!d.selection_finish());assert!(d.geometry_cancel());
        assert_eq!(d.view.pan,camera.pan);assert_eq!(d.view.zoom,camera.zoom);
        assert_eq!(d.editor.revision(),0);
    }
    assert!(d.run_command(65));
    let mut page=d.geometry.page.take().unwrap();
    let timeout=Instant::now()+Duration::from_secs(6);
    loop{
        page.refresh_trim(&d);
        if page.detection.is_none(){break;}
        assert!(Instant::now()<timeout);
        std::thread::yield_now();
    }
    assert_eq!(page.m.rect,[76.,30.,187.,110.]);
    let plan=page.m.plan(d.color,d.background);
    d.edit_pixels("修边",move|d,w|plan.apply(d,w));settle(&mut d);
    assert_eq!(d.editor.doc().dimensions(),[111,80]);
    assert!(d.run_command(67));settle(&mut d);
    assert_eq!(d.editor.doc().dimensions(),[264,142]);
    for x in 0..264{assert_eq!(d.editor.doc().active_layer().pixels.pixel(x,30),old.pixel(x,30));}
    d.undo();assert_eq!(d.editor.doc().dimensions(),[111,80]);
    d.undo();assert_eq!(d.editor.revision(),0);
}

impl Desk{
    pub(crate) fn creative_page_example(&mut self,code:u16){
        self.creative_example(0);
        assert!(self.run_command(code));
        let page=self.geometry.page.as_mut().unwrap();
        assert!(page.sketch.is_some());
        let [w,h]=page.m.size;
        match code{
            60=>page.m.set_dimensions(0,w*0.80,false),
            64=>page.m.level_drag([w*0.1,h*0.3],[w*0.8,h*0.46],true,false,1.),
            _=>{page.m.rect=[w*0.12,h*0.10,w*0.87,h*0.90];page.m.normalize();}
        }
    }
    pub(crate) fn page_example(&mut self,code:u16){
        assert!(self.run_command(code));
        let page=self.geometry.page.as_mut().unwrap();
        page.inspector=true;
        let m=&mut page.m;
        match code{
            60=>m.set_dimensions(0,1536.,false),
            61=>{m.set_dimensions(0,2240.,false);m.set_dimensions(1,1440.,false);}
            62=>{m.rect=[210.,72.,1710.,1010.];m.angle=4.;m.normalize();}
            63=>{m.quad=[[300.,100.],[1740.,160.],[1800.,960.],[98.,977.]];}
            _=>{}
        }
    }
}
