use super::*;
use mousedraw_rulers::{Ellipse,Guide,Hatching,Lazy};

impl Desk{
    pub(crate) fn test_camera_lock(&mut self,locked:bool){
        assert!(self.creative_active());
        self.set_camera_lock(locked);
    }

    /// Public CI renders only the synthetic test canvas supplied by the studio.
    pub(crate) fn creative_example(&mut self,kind:u8){
        self.focus=false;
        self.gallery.open=false;
        self.shell.options.layout=Mode::Sketch;
        self.shell.active_layout=Mode::Sketch;
        self.shell.options.creative=true;
        self.shell.options.creative_rows=[0;6];
        self.shell.options.rail=true;
        self.shell.layer_strip=true;
        self.panel=false;
        self.brush_open=false;
        let size=self.editor.doc().dimensions();
        self.creative.switch(self.projects.current.key,size);
        let [w,h]=size.map(|n|n as f32);
        match kind{
            1=>self.creative_panel(Pane::Catalog),
            2|3=>{
                self.tracing.set_guide(Guide::Ellipse(Ellipse{
                    center:[w*0.52,h*0.51],major:w.min(h)*0.37,minor:w.min(h)*0.21,angle:-0.39,
                }));
                self.tracing.set_lazy(Lazy{enabled:true,radius:50.,rubber_band:true});
                self.tracing.set_hatching(Hatching{enabled:true,spacing:12.,angle:None});
                self.creative.active=Some(Aux::Ellipse);
                if kind==3{self.creative_panel(Pane::Parameters);}
            }
            4=>self.choose_space(Kind::Perspective3),
            5=>self.choose_symmetry(Symmetry::fan(6,1.,true,true)),
            6=>{
                self.view.fitted=false;
                self.view.zoom=1680./w.max(1.);
                self.view.pan=vec2(93.,54.);
                self.view.radians=0.23;
                self.navigator_fixture();
            }
            7=>self.creative_select(Aux::Clone),
            8=>{self.creative_panel(Pane::Size);}
            9=>{self.run_command(373);}
            10=>{self.run_command(135);}
            11=>self.creative_panel(Pane::Edit),
            _=>{}
        }
    }
}

fn scene()->Desk{
    let mut d=Desk::new(Default::default(),true,None);
    d.creative_example(0);
    d.view.layout(Rect::from_min_size(Pos2::ZERO,vec2(1280.,800.)));
    d
}
#[test]
fn brush_selection_uses_its_own_diameter_opacity_and_subtract_state(){
    let mut d=scene();
    let before=(d.brush().size,d.brush().opacity,d.brush().smudge_strength);
    d.creative_selection_tool(3);
    d.creative_selection_set_pen(92.,0.45,true);
    assert_eq!((d.ink_value(true),d.ink_value(false)),(92.,0.45));
    d.set_ink_value(true,3030.);
    d.set_ink_value(false,0.25);
    assert_eq!(d.creative_selection_pen(),Some((1200.,0.25,true)));
    d.set_ink_value(true,0.1);
    assert_eq!(d.creative_selection_pen(),Some((1.,0.25,true)));
    assert!(d.creative_selection_close(false));
    assert_eq!((d.brush().size,d.brush().opacity,d.brush().smudge_strength),before);
}
#[test]
fn tablet_is_opt_in_and_matches_the_reference_geometry(){
    let d=Desk::new(Default::default(),true,None);
    assert!(!d.shell.options.creative);
    assert!(!d.creative_active());
    let screen=Rect::from_min_size(Pos2::ZERO,vec2(1280.,800.));
    assert_eq!(bar::center_bar(screen,0.,false),Rect::from_min_size(pos2(494.,8.),vec2(292.,61.)));
    assert_eq!(bar::catalog_rect(screen),Rect::from_min_size(pos2(881.,8.),vec2(390.,688.)));
    for size in [vec2(355.,640.),vec2(490.,334.),vec2(800.,1280.),vec2(1280.,800.)]{
        let screen=Rect::from_min_size(pos2(8.,20.),size);
        assert!(screen.contains_rect(bar::catalog_rect(screen)));
        for tabs in [false,true]{assert!(screen.contains_rect(bar::center_bar(screen,0.,tabs)));}
    }
}
#[test]
fn scrolling_a_single_row_clamps_and_does_not_change_any_other_offset(){
    let mut row=[0u8;6];
    catalog::Row::shift(&mut row[1],5,8);
    catalog::Row::shift(&mut row[4],1,6);
    assert_eq!(row,[0,4,0,0,1,0]);
    catalog::Row::shift(&mut row[1],-7,8);
    catalog::Row::shift(&mut row[4],2,4);
    assert_eq!(row,[0;6]);
}
#[test]
fn brush_bar_clears_the_live_layer_strip_on_either_side_of_narrow_screens(){
    let mut d=scene();
    for width in [320.,355.,384.,540.,768.,1280.]{
        let screen=Rect::from_min_size(pos2(12.,31.),vec2(width,720.));
        let reserve=d.creative_rail_width(screen);
        assert_eq!(reserve,if width<580.{54.}else{69.});
        for left in [false,true]{
            let side=if left{screen.left()}else{screen.right()-reserve};
            let rail=Rect::from_min_size(pos2(side,screen.top()+54.),vec2(reserve,screen.height()-54.));
            for tabs in [false,true]{
                let base=bar::center_bar(screen,0.,tabs);
                let toolbar=bar::avoid_rail(base,screen,reserve,left);
                assert!(!toolbar.intersects(rail));
                assert!(screen.contains_rect(toolbar));
                assert!((toolbar.width()-8.)/6.>=40.);
            }
        }
    }
    assert!(!d.creative_rail_hidden());
    d.creative_menu();
    assert!(d.creative_rail_hidden());
    assert!(d.creative_cancel());
    assert!(!d.creative_rail_hidden());
}
#[test]
fn hiding_or_locking_the_grid_does_not_disable_stroke_projection(){
    let mut d=scene();
    let a=Point::new(830.,560.);
    for k in [Kind::Perspective1,Kind::Perspective2,Kind::Perspective3,Kind::Fisheye,Kind::Isometric,Kind::Grid]{
        d.choose_space(k);
        let space=d.creative.space.as_mut().unwrap();
        assert_eq!(space.rules.items.len(),1);
        assert_eq!(space.kind(),k);
        space.grid=false;
        space.rule_mut().locked=true;
        let mut track=d.creative_space().unwrap().begin(a,1.,"").unwrap();
        let next=track.update(Point::new(a.x+80.,a.y+3.),false,|_,_|{});
        assert!(next.valid());
        assert!(track.active().is_some());
        d.creative.space.as_mut().unwrap().rules.snap=false;
        assert!(d.creative_space().unwrap().begin(a,1.,"").is_none());
    }

}
#[test]
fn switching_helpers_preserves_lazy_hatch_and_only_one_axis(){
    let mut d=scene();
    d.creative_select(Aux::Lazy);
    d.creative_select(Aux::Hatch);
    d.creative_select(Aux::Line);
    assert!(d.tracing.awaiting_axis());
    d.choose_space(Kind::Perspective2);
    assert_eq!(d.tracing.settings().tool,Axis::Off);
    d.creative_select(Aux::Ellipse);
    assert!(d.creative_space().is_none());
    assert!(!d.creative_enabled(Aux::Line));
    assert!(d.creative_enabled(Aux::Ellipse));
    d.close_aux(Aux::Lazy);
    assert!(d.tracing.settings().hatching.enabled);
    assert!(!d.tracing.settings().lazy.enabled);
    d.creative_toggle();
    assert!(!d.tracing.active());
    d.creative_toggle();
    assert!(d.tracing.active());
}
#[test]
fn project_switch_and_dimension_change_do_not_reuse_a_foreign_grid(){
    let mut c=Creative::default();
    c.switch(231,[1280,800]);
    c.space=Some(Space::new(Kind::Grid,[1280,800]));
    c.switch(441,[1280,800]);
    assert!(c.space.is_none());
    c.switch(231,[1280,800]);
    assert_eq!(c.space.as_ref().unwrap().kind(),Kind::Grid);
    c.switch(231,[512,512]);
    assert!(c.space.is_none());
}
#[test]
fn locate_all_handles_restores_pan_rotation_mirror_and_zoom(){
    let mut v=View::new([1700,915]);
    v.layout(Rect::from_min_size(Pos2::ZERO,vec2(1000.,900.)));
    v.gesture(pos2(100.,150.),pos2(215.,330.),1.7,0.32);
    v.mirror=true;
    let before=v;
    let mut s=Space::new(Kind::Perspective3,[1700,915]);
    s.locate(&mut v);
    assert!(s.rule().points.iter().all(|p|v.rect.contains(v.screen(at(*p)))));
    s.locate(&mut v);
    assert_eq!(before.pan,v.pan);
    assert_eq!(before.zoom,v.zoom);
    assert_eq!(before.radians,v.radians);
    assert_eq!(before.mirror,v.mirror);
}
#[test]
fn changing_rulers_restores_the_camera_while_retaining_lock_and_a_new_viewport(){
    let mut d=scene();
    d.choose_space(Kind::Perspective2);
    d.creative.space.as_mut().unwrap().locate(&mut d.view);
    assert!(!d.view.fitted);
    let next=Rect::from_min_size(pos2(4.,8.),vec2(485.,687.));
    d.view.layout(next);
    d.set_camera_lock(true);
    d.choose_space(Kind::Perspective3);
    assert!(d.view.locked&&d.view.fitted);
    assert_eq!(d.view.rect,next);
    let mut expected=View::new(d.editor.doc().dimensions());
    expected.layout(next);
    assert_eq!(d.view.zoom,expected.zoom);
    d.set_camera_lock(false);
    d.creative.space.as_mut().unwrap().locate(&mut d.view);
    d.close_aux(Aux::Space);
    assert!(d.creative.space.is_none());
    assert_eq!(d.view.zoom,expected.zoom);
    assert_eq!(d.view.pan,expected.pan);
}
#[test]
fn cropped_navigator_uses_canvas_transform_with_mirroring(){
    let thumb=Rect::from_min_size(pos2(24.,10.),vec2(190.,90.));
    let mut v=View::new([1900,900]);
    v.layout(Rect::from_min_size(Pos2::ZERO,vec2(800.,620.)));
    for mirror in [false,true]{
        v.mirror=mirror;
        v.zoom=0.75;
        v.radians=-0.47;
        v.pan=vec2(263.,-125.);
        let polygon=navigator::viewport(&v,thumb);
        assert!(polygon.len()>=3&&polygon.len()<=8);
        assert!(polygon.iter().all(|q|thumb.expand(0.001).contains(*q)));
        for q in polygon{
            let original=((q-thumb.min)*10.).to_pos2();
            assert!(v.rect.expand(0.01).contains(v.screen(original)));
        }
    }
}
#[test]
fn camera_lock_preserves_tool_pose_and_explicit_layout_reflow(){
    let mut d=scene();
    let view=d.view;
    d.set_camera_lock(true);
    d.view.gesture(pos2(402.,404.),pos2(213.,280.),1.85,0.52);
    assert_eq!(d.view.pan,view.pan);
    assert_eq!(d.view.zoom,view.zoom);
    assert_eq!(d.view.radians,view.radians);
    d.view.layout(Rect::from_min_size(Pos2::ZERO,vec2(800.,1280.)));
    assert!(d.view.fitted);
    assert_ne!(d.view.zoom,view.zoom);
    d.creative_toggle();
    assert!(!d.view.locked);
    d.view.gesture(d.view.rect.center(),d.view.rect.center(),1.5,0.);
    assert!(!d.view.fitted);
}

#[test]
fn modal_catalog_captures_the_first_outside_press_and_back_dismisses_it(){
    let mut d=scene();
    d.creative_menu();
    let canvas=pos2(246.,260.);
    assert!(d.creative_blocked(canvas));
    assert!(d.creative_cancel());
    assert!(!d.creative_blocked(canvas));
    assert!(!d.creative_cancel());
}
#[test]
fn canceled_anchor_drag_restores_symmetry_and_lock_leaves_no_capture(){
    let mut d=scene();
    d.choose_symmetry(Symmetry::fan(5,0.72,true,true));
    let start=d.view.rect.center();
    d.creative.handle(handles::Target::Move,start,d.view.rect);
    let before=d.aids.preferences().clone();
    let first=Pointer{id:6,source:Source::Pen,phase:Phase::Down,x:start.x,y:start.y,
        pressure:0.5,tilt_x:0.,tilt_y:0.,azimuth:0.,time_us:0,buttons:1};
    assert!(d.creative_pointer(first,start));
    assert!(d.creative_pointer(Pointer{phase:Phase::Move,..first},start+vec2(56.,72.)));
    assert_ne!(d.aids.preferences(),&before);
    assert!(d.creative_pointer(Pointer{phase:Phase::Cancel,..first},start));
    assert_eq!(d.aids.preferences(),&before);
    d.creative.axis_lock=true;
    assert!(!d.creative_pointer(first,start));
    assert!(!d.guides_captured());
}
