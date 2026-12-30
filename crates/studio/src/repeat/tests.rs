use super::*;
use mousedraw_canvas::{Depth,Editor};
use std::time::Instant;
const INK:[u16;4]=[231,14131,533,45123];
impl Desk{
    pub(crate) fn creative_repeat_example(&mut self,n:u8){
        self.creative_example(0);
        self.editor.edit("合成图案样本",|doc|{
            let [w,h]=doc.dimensions();
            let x0=w/2+w/12;let y0=h/2-h/16;
            let mut pixels=mousedraw_canvas::Tiles::default();
            for j in 0..95{
                let t=j as f32/94.;
                let x=x0+(t*99.+(std::f32::consts::PI*t).sin()*28.).round()as u32;
                let y=y0+j;
                let width=2+((1.-t)*t*26.)as u32;
                for i in 0..width{
                    pixels.row_mut(x+i,y,w)[0]=[8100,9300,13000,65535];
                }
            }
            doc.active_mut().pixels=pixels;
            Ok(())
        }).unwrap();
        self.after_history();
        self.repeat_command(n);settle(self,false);
        let s=self.repeat.session.as_mut().expect("enter repeat tool");
        let [w,h]=s.source.size.map(f64::from);
        match n{
            1=>s.spec.path=(0..64).map(|i|{
                let t=i as f64/63.;
                [w*(0.16+0.68*t),h*(0.53+0.18*(std::f64::consts::TAU*t).sin())]
            }).collect(),
            2=>{
                s.spec.rectangle=Some([(w*0.23)as i32,(h*0.24)as i32,(w*0.79)as i32,(h*0.81)as i32]);
                s.spec.spacing=[146,137];
            }
            3=>{
                let [x,y,r,b]=s.source.bounds;
                s.spec.rectangle=Some([x-32,y-26,r+32,b+26]);
                s.spec.mirror[0]=true;s.spec.skew[0]=true;
            }
            _=>{}
        }
        s.changed(self.now);settle(self,true);
    }
}
fn desk()->Desk{
    let mut d=Desk::new(Default::default(),false,None);
    d.size=[1280,800];
    let mut doc=Document::new(128,80,Depth::Sixteen).unwrap();
    doc.active_mut().pixels.row_mut(80,40,128)[0]=INK;
    d.view=View::new(doc.dimensions());
    d.view.layout(Rect::from_min_size(Pos2::ZERO,vec2(1280.,800.)));
    d.view.zoom=4.;d.view.fitted=false;
    d.editor=Editor::new(doc);d
}
fn settle(d:&mut Desk,exact:bool){
    let end=Instant::now()+Duration::from_secs(12);
    while d.repeat.opening.is_some()||d.edits.busy()||
        exact&&d.repeat.session.as_ref().is_some_and(|s|s.result.is_none()){
        d.now+=0.01;
        d.tick_edits();d.tick_repeat();
        assert!(Instant::now()<end,"{} {:?}",d.message,d.repeat.session.as_ref().map(|s|&s.warning));
        std::thread::yield_now();
    }
}
fn packet(d:&mut Desk,source:Source,phase:Phase,q:Pos2){
    let v=d.view.screen(q);
    let event=Pointer{id:1,phase,source,x:v.x,y:v.y,pressure:0.64,tilt_x:0.,tilt_y:0.,azimuth:0.,
        time_us:(d.now*1e6)as u64,buttons:1};
    assert!(d.repeat_pointer(event,v));
    d.now+=0.01;
}
#[test]
fn path_captures_a_pen_release_during_opening_and_confirms_exactly_once(){
    let mut d=desk();
    d.repeat_command(1);
    packet(&mut d,Source::Pen,Phase::Down,pos2(12.5,17.5));
    packet(&mut d,Source::Pen,Phase::Move,pos2(44.5,17.5));
    packet(&mut d,Source::Pen,Phase::Up,pos2(93.5,17.5));
    settle(&mut d,true);
    assert_eq!(d.editor.revision(),0);
    assert!(!d.repeat.captured());
    assert!(d.repeat_accept());
    settle(&mut d,false);
    assert_eq!(d.editor.doc().active_layer().pixels.pixel(12,17),INK);
    assert_eq!(d.editor.doc().active_layer().pixels.pixel(93,17),INK);
    assert_eq!(d.editor.doc().active_layer().pixels.pixel(80,40),INK);
    assert!(d.editor.undo());
    assert!(!d.editor.undo());
}
#[test]
fn pan_interrupt_and_cancel_do_not_publish_a_transform(){
    let mut d=desk();
    d.view.mirror=true;d.view.radians=0.32;
    d.finger_paint=false;
    let before=d.editor.doc().active_layer().pixels.token();
    d.repeat_command(0);settle(&mut d,false);
    packet(&mut d,Source::Finger,Phase::Down,pos2(4.,5.));
    packet(&mut d,Source::Finger,Phase::Move,pos2(12.,5.));
    packet(&mut d,Source::Finger,Phase::Up,pos2(12.,5.));
    assert!(d.view.pan.length()>20.);
    let center=d.repeat.session.as_ref().unwrap().spec.center;
    packet(&mut d,Source::Pen,Phase::Down,pos2(56.,24.));
    packet(&mut d,Source::Pen,Phase::Move,pos2(62.,34.));
    assert!(d.repeat.captured());
    d.repeat_interrupt();
    assert_eq!(d.repeat.session.as_ref().unwrap().spec.center,center);
    assert!(!d.repeat.captured());
    assert!(d.repeat_cancel());
    assert!(before.matches(&d.editor.doc().active_layer().pixels));
    assert!(!d.editor.undo());
}
#[test]
fn a_changed_target_cannot_receive_a_pending_tile(){
    let mut d=desk();
    d.repeat_command(3);settle(&mut d,false);
    d.editor.edit("更新图层",|doc|{doc.active_mut().pixels.row_mut(7,3,128)[0]=INK;Ok(())}).unwrap();
    d.tick_repeat();
    assert!(!d.repeat.active());assert!(!d.repeat_accept());
    assert_eq!(d.editor.doc().active_layer().pixels.pixel(7,3),INK);
    assert!(d.editor.undo());assert!(!d.editor.undo());
}
