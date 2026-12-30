use super::*;
use mousedraw_canvas::Editor;
use std::time::{Duration,Instant};

impl Desk{
    pub(crate) fn creative_fill_example(&mut self,n:u8){
        self.creative_example(0);
        if self.creative_filling(){self.creative_fill_close(false);}
        self.color=[198,69,52];
        self.background=[65,133,217];
        let screen=Rect::from_min_size(Pos2::ZERO,vec2(self.size[0]as f32,self.size[1]as f32)/self.ppp);
        self.view.layout(screen);
        self.view.fitted=false;
        self.view.zoom=(screen.width()/self.view.size.x).max(screen.height()/self.view.size.y)*1.02;
        self.view.radians=0.;
        self.view.pan=Vec2::ZERO;
        assert!(self.creative_fill_open(270),"{}",self.message);
        let s=self.gradient.creative.as_mut().unwrap();
        let m=&mut s.model;
        let at=|x:f32,y:f32|point(self.view.document(pos2(screen.width()*x/720.,screen.height()*y/450.)));
        m.a=at(154.,127.);
        m.b=at(438.,323.);
        m.placed=true;
        m.layer=true;
        let mut ramp=Ramp::pair([64038,46580,21138],[5734,29241,48972]);
        ramp.colors.insert(1,Ink::new(0.44,[55372,22565,19078]));
        ramp.colors.insert(2,Ink::new(0.68,[34028,14212,37661]));
        m.ramp=Arc::new(ramp);
        m.select(match n{1=>Style::Radial,2=>Style::Angle,3=>Style::Pattern,6=>Style::Solid,_=>Style::Linear});
        s.popup=match n{4=>Popup::Styles,5=>Popup::Colors(Some(1)),_=>Popup::None};
    }
    pub(crate) fn creative_fill_ready(&self)->Result<bool>{
        let sheet=self.gradient.creative.as_ref().ok_or("填充没有打开")?;
        if !sheet.warning.is_empty(){return Err(sheet.warning.clone());}
        let overlay=&self.gradient.overlay;
        if !overlay.error.is_empty(){return Err(overlay.error.clone());}
        Ok(!sheet.queued&&!overlay.active()&&overlay.image.is_some())
    }
}

fn scene(depth:Depth)->Desk{
    let mut d=Desk::new(Default::default(),false,None);
    d.size=[900,650];
    d.editor=Editor::new(Document::new(96,64,depth).unwrap());
    d.view=crate::View::new([96,64]);
    d.view.layout(Rect::from_min_size(Pos2::ZERO,vec2(900.,650.)));
    d.view.zoom=4.;d.view.fitted=false;
    d.creative_example(0);
    d.tick_selection();
    assert!(d.creative_fill_open(270));
    d
}
fn wait(d:&mut Desk){
    let until=Instant::now()+Duration::from_secs(12);
    loop{
        d.now+=0.03;d.tick_edits();d.tick_gradient();
        if !d.edits.busy()&&!d.gradient.overlay.active(){break;}
        assert!(Instant::now()<until,"{}",d.message);
        std::thread::sleep(Duration::from_millis(1));
    }
}
fn stroke(d:&mut Desk,a:Pos2,b:Pos2){
    for (phase,q) in [(Phase::Down,a),(Phase::Move,b),(Phase::Up,b)]{
        let p=Pointer{id:8,source:Source::Pen,phase,x:q.x,y:q.y,buttons:1,
            tilt_x:0.,tilt_y:0.,pressure:0.84,azimuth:0.,time_us:9125};
        assert!(d.gradient_pointer(p,q),"{:?} at {:?}",phase,q);
    }
}
#[test]
fn line_radial_sweep_and_cloud_keep_the_same_handles_and_local_undo(){
    let mut d=scene(Depth::Sixteen);
    let revision=d.editor.revision();
    let a=d.view.screen(pos2(14.,11.));
    let b=d.view.screen(pos2(80.,43.));
    stroke(&mut d,a,b);
    let s=d.gradient.creative.as_mut().unwrap();
    let anchor=(s.model.a,s.model.b);
    assert_eq!((display(anchor.0),display(anchor.1)),(pos2(14.,11.),pos2(80.,43.)));
    for mode in [Style::Radial,Style::Angle,Style::Pattern]{
        s.select(mode);
        assert_eq!((s.model.a,s.model.b),anchor);
    }
    let q=a.lerp(b,0.5);
    stroke(&mut d,q,q+vec2(12.,8.));
    let m=&d.gradient.creative.as_ref().unwrap().model;
    assert_eq!(m.shifted,vec2(3.,2.));
    let (q,src)=m.recipe().unwrap();
    assert!(src.is_some());
    assert!(display(q.spec.location(0.5,0.5)).distance(m.center())<0.0001);
    assert!(d.gradient_history(false));
    assert_eq!(d.gradient.creative.as_ref().unwrap().model.shifted,Vec2::ZERO);
    assert!(d.gradient_history(false));
    assert_eq!(d.gradient.creative.as_ref().unwrap().model.style,Style::Angle);
    assert!(d.gradient_history(true));
    assert_eq!(d.gradient.creative.as_ref().unwrap().model.style,Style::Pattern);
    wait(&mut d);
    assert!(d.creative_fill_ready().unwrap());
    assert_eq!(d.editor.revision(),revision);
    assert!(d.creative_fill_close(false));
    assert!(!d.editor.can_undo()&&d.gradient.overlay.image.is_none());
}

#[test]
fn floating_cancel_and_confirmation_are_beyond_the_line_at_reference_scale(){
    let view=Rect::from_min_size(Pos2::ZERO,vec2(720.,450.));
    let (bar,s)=panel::layout(view);
    assert_eq!(bar,Rect::from_min_max(pos2(243.,16.),pos2(477.,51.)));
    assert_eq!(s,1.);
    for commit in [false,true]{
        let mut d=scene(Depth::Sixteen);
        d.view.layout(view);
        let a=d.view.screen(pos2(14.,11.));
        let b=d.view.screen(pos2(78.,43.));
        stroke(&mut d,a,b);
        let axis=(b-a).normalized();
        let button=if commit{b+axis*19.}else{a-axis*19.};
        stroke(&mut d,button,button);
        wait(&mut d);
        assert!(!d.creative_filling());
        assert_eq!(d.editor.can_undo(),commit);
        if commit{assert!(d.editor.undo());assert!(!d.editor.can_undo());}
    }
}
#[test]
fn stop_insert_drag_preserves_16_bit_colours_and_does_not_touch_desktop_settings(){
    let mut d=scene(Depth::Sixteen);
    let old=d.gradient.settings.clone();
    let a=d.view.screen(pos2(14.,11.));
    let b=d.view.screen(pos2(80.,43.));
    stroke(&mut d,a,b);
    let mid=a.lerp(b,0.5);
    stroke(&mut d,mid,mid);
    assert!(d.gradient_cancel());
    let exact=[4101,59725,1318];
    let s=d.gradient.creative.as_mut().unwrap();
    assert_eq!(s.model.ramp.colors.len(),3);
    s.model.stops().colors[1].set(exact);
    stroke(&mut d,mid,a.lerp(b,0.65));
    let s=d.gradient.creative.as_ref().unwrap();
    assert_eq!(s.model.ramp.colors[1].value(),exact);
    assert!((s.model.ramp.colors[1].stop.at-0.65).abs()<1e-6);
    assert!(d.creative_fill_close(false));
    assert_eq!(d.gradient.settings,old);
}
#[test]
fn all_five_accepted_modes_use_the_same_full_precision_render_recipe(){
    for depth in [Depth::Eight,Depth::Sixteen]{
        let mut d=scene(depth);
        for style in Style::ALL{
            if !d.creative_filling(){assert!(d.creative_fill_open(270));}
            let s=d.gradient.creative.as_mut().unwrap();
            s.model.select(style);
            s.model.placed=true;
            s.model.layer=false;
            s.model.mirror=true;
            s.model.reverse=true;
            s.model.solid=[1342,50817,65371];
            let (q,tile)=s.model.recipe().unwrap();
            let mut reference=d.editor.doc().clone();
            let ctx=mousedraw_workset::Context::standalone();
            let mut work=mousedraw_edits::Work::new(&ctx,64*MIB);
            mousedraw_edits::gradient::apply(&mut reference,&q,tile.as_ref().map(|v|&v.pixels),&mut work).unwrap();
            assert!(d.creative_fill_close(true));
            wait(&mut d);
            assert!(!d.creative_filling(),"{}",d.message);
            for y in 0..64{
                for x in 0..96{
                    assert_eq!(d.editor.doc().current_plane().pixel(x,y),reference.current_plane().pixel(x,y),"{style:?} {depth:?}");
                }
            }
            assert!(d.editor.undo());
        }
    }
}
#[test]
fn cloud_texture_repeats_across_tile_boundaries_without_losing_low_bits(){
    for i in 0..17{
        let t=i as f64/17.;
        assert_eq!(cloud::sample(0.,t),cloud::sample(1.,t));
        assert_eq!(cloud::sample(t,0.),cloud::sample(t,1.));
    }
    let tile=cloud::cloud();
    assert!(Arc::ptr_eq(&tile,&cloud::cloud()));
    assert!((0..tile.height).any(|y|tile.pixels.pixel(8,y)[1]%257!=0));
}
#[test]
fn external_edits_never_receive_an_outdated_fill(){
    let mut d=scene(Depth::Sixteen);
    d.creative_fill_open(101);
    d.editor.edit("new selection",|doc|{
        doc.selection=Some(mousedraw_canvas::Selection::new(doc.dimensions(),0));Ok(())
    }).unwrap();
    let revision=d.editor.revision();
    assert!(!d.creative_fill_close(true));
    assert!(!d.edits.busy()&&!d.creative_filling());
    assert_eq!(d.editor.revision(),revision);
}
