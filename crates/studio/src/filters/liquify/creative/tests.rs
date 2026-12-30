use super::*;
use crate::{Pointer,Phase,Source};

impl Desk{
    pub(crate) fn creative_liquid_example(&mut self,grid:bool){
        self.creative_example(0);
        assert!(self.filter_command(284));
        let session=self.filters.panel.as_mut().unwrap();
        session.liquid.guide.grid=grid;
        let Op::Liquify(old)=&session.step.op else{unreachable!()};
        let mut next=(**old).clone();
        let mut g=next.resolve().unwrap();
        let size=self.editor.doc().dimensions();
        let [w,h]=size.map(|n|n as f32);
        let from=Point{xy:[w*0.42,h*0.49],pressure:0.9};
        let to=Point{xy:[w*0.55,h*0.40],pressure:1.};
        let brush=Brush{size:(0.29*w.min(h)).clamp(35.,900.),..Default::default()};
        let op=Operation::Brush(Tool::Warp,brush,vec![Motion{from,to,seconds:0.1,reverse:false}],None);
        g.apply(size,op,&mousedraw_workset::Context::standalone()).unwrap();
        next.set_grid(g);
        session.liquid.history.push((**old).clone(),&next,true);
        session.step.op=Op::Liquify(Arc::new(next));
        session.liquid.brush=brush;
    }
}

#[test]
fn toolbar_is_fully_touchable_in_landscape_and_short_windows(){
    let l=Layout::new(Rect::from_min_size(Pos2::ZERO,vec2(720.,450.)));
    assert!((l.dock.left()-192.).abs()<1.);
    assert_eq!(l.dock.top(),333.);
    assert_eq!(l.dock.bottom(),420.);
    for i in 0..7{
        assert!((l.tool(i).center().x-(219.+47.*i as f32)).abs()<1.);
    }
    for size in [vec2(384.,690.),vec2(1280.,800.),vec2(305.,214.),vec2(640.,146.)]{
        let screen=Rect::from_min_size(pos2(10.,19.),size);
        let l=Layout::new(screen);
        assert!(screen.contains_rect(l.dock)&&screen.contains_rect(l.settings));
        for i in 0..7{
            assert!(l.dock.expand(0.005).contains_rect(l.tool(i)));
            assert!(l.blocked(l.tool(i).center()));
        }
        for i in 0..5{assert!(l.dock.expand(0.005).contains_rect(l.top(i)));}
    }
    assert_eq!(toolbar::from_fraction(0.,1200.),1.);
    assert_eq!(toolbar::from_fraction(1.,4096.),4096.);
}

fn pen(d:&Desk,phase:Phase,p:Pos2,time:u64)->Pointer{
    Pointer{id:23,source:Source::Pen,phase,x:p.x*d.ppp,y:p.y*d.ppp,
        buttons:1,time_us:time,pressure:0.8,tilt_x:0.,tilt_y:0.,azimuth:0.}
}
#[test]
fn projected_pen_coordinates_respect_zoom_rotation_mirror_and_toolbar_hit_testing(){
    let mut d=Desk::new(Default::default(),true,None);
    d.ppp=2.25;
    let mut view=d.view;
    view.layout(Rect::from_min_size(Pos2::ZERO,vec2(1280.,800.)));
    view.radians=0.42;view.mirror=true;view.pan=vec2(-31.,29.);
    let layout=Layout::new(view.rect);
    let mut panel=Panel::default();
    let mut model=Liquify::new(Grid::blank(d.editor.doc().dimensions(),true).unwrap());
    let at=view.size*0.46;
    let pos=view.screen(at.to_pos2());
    panel.send(&d,&mut view,&layout,&mut model,pen(&d,Phase::Down,layout.top(2).center(),0),false,false).unwrap();
    assert!(panel.capture.is_none());
    panel.send(&d,&mut view,&layout,&mut model,pen(&d,Phase::Down,pos,1),false,false).unwrap();
    let sample=panel.capture.as_ref().unwrap().sample();
    assert!((vec2(sample.xy[0],sample.xy[1])-at).length()<0.01);
    assert!(sample.pressure>0.);
    panel.send(&d,&mut view,&layout,&mut model,pen(&d,Phase::Cancel,pos,2),false,false).unwrap();
    assert!(panel.capture.is_none()&&!panel.queue.busy());
    assert!(!model.grid().unwrap().active());
}
#[test]
fn cancel_of_new_stroke_retains_the_previous_queued_release(){
    let d=Desk::new(Default::default(),true,None);
    let mut panel=Panel::default();
    let mut model=Liquify::new(Grid::blank(d.editor.doc().dimensions(),true).unwrap());
    let area=Rect::from_min_size(Pos2::ZERO,vec2(400.,300.));
    for (i,phase) in [Phase::Down,Phase::Up,Phase::Down,Phase::Cancel].into_iter().enumerate(){
        let at=pos2(121.+i as f32*7.,104.);
        panel.packet(&d,at,pen(&d,phase,at,i as u64*2500),area,false,&mut model).unwrap();
    }
    assert_eq!(panel.queue.commands_len(),1);
    assert!(panel.capture.is_none());
}
#[test]
fn rewind_edits_only_the_local_field_and_cancel_does_not_replace_pixels(){
    let mut d=Desk::new(Default::default(),true,None);
    let before=d.editor.doc().active_layer().pixels.clone();
    let rev=d.editor.revision();
    d.creative_liquid_example(true);
    let s=d.filters.panel.as_mut().unwrap();
    let Op::Liquify(old)=&s.step.op else{unreachable!()};
    let mut next=(**old).clone();
    assert!(next.grid().unwrap().active());
    s.liquid.undo(&mut next,false);
    assert!(!next.grid().unwrap().active());
    s.liquid.dirty=false;
    s.liquid.undo(&mut next,true);
    assert!(next.grid().unwrap().active());
    assert!(d.cancel_filter());
    assert_eq!(d.editor.revision(),rev);
    assert!(d.editor.doc().active_layer().pixels.same(&before));
}
#[test]
fn toolbar_grid_before_and_rewind_follow_real_pressed_and_released_events(){
    let d=Desk::new(Default::default(),true,None);
    let mut panel=Panel::default();
    let size=[304,197];
    let mut model=Liquify::new(Grid::blank(size,true).unwrap());
    let mut grid=model.resolve().unwrap();
    let from=Point{xy:[117.,85.],pressure:0.6};
    let to=Point{xy:[148.,119.],pressure:0.85};
    let op=Operation::Brush(Tool::Warp,Brush::default(),vec![Motion{from,to,seconds:0.1,reverse:false}],None);
    grid.apply(size,op,&mousedraw_workset::Context::standalone()).unwrap();
    let before=model.clone();
    model.set_grid(grid);
    panel.history.push(before,&model,true);
    let screen=Rect::from_min_size(Pos2::ZERO,vec2(720.,450.));
    let layout=Layout::new(screen);
    let mut tick=|event:Option<(Rect,bool)>|{
        let mut raw=egui::RawInput{screen_rect:Some(screen),..Default::default()};
        if let Some((r,pressed))=event{
            let pos=r.center();
            raw.events.push(egui::Event::PointerMoved(pos));
            raw.events.push(egui::Event::PointerButton{pos,button:egui::PointerButton::Primary,pressed,modifiers:Default::default()});
        }
        let mut compare=false;
        let _=d.context.run(raw,|ctx|{
            egui::CentralPanel::default().frame(Frame::NONE).show(ctx,|ui|{
                compare=panel.compare(ui,&layout);
                assert!(!panel.toolbar(&d,ui,&layout,&mut model,compare,true));
            });
        });
        panel.dirty=false;
        (panel.guide.grid,compare,model.grid().unwrap().active())
    };
    assert_eq!(tick(None),(false,false,true));
    tick(Some((layout.top(1),true)));
    assert_eq!(tick(Some((layout.top(1),false))),(true,false,true));
    assert_eq!(tick(Some((layout.top(3),true))),(true,true,true));
    assert_eq!(tick(Some((layout.top(3),false))),(true,false,true));
    tick(Some((layout.tool(6),true)));
    assert_eq!(tick(Some((layout.tool(6),false))),(true,false,false));
}
