use super::*;
use crate::{Event,Phase,Pointer,Source};
use std::time::Duration;

fn frame(d:&mut Desk){
    let _=d.run(Duration::from_secs_f64(d.now+1./60.));
}
fn desk(mode:Mode)->Desk{
    let mut d=Desk::new(Default::default(),true,None);
    d.size=[1280,800];
    d.choose_layout(mode);
    for _ in 0..4{frame(&mut d);}
    d
}
fn tap(d:&mut Desk,p:Pos2,source:Source){
    for phase in [Phase::Down,Phase::Up]{
        d.event(Event::Pointer(Pointer{source,id:7,phase,x:p.x*d.ppp,y:p.y*d.ppp,
            buttons:u32::from(phase==Phase::Down),pressure:0.8,tilt_x:0.,tilt_y:0.,azimuth:0.,
            time_us:(d.now*1e6)as u64}));
        frame(d);
    }
    for _ in 0..3{frame(d);}
}
fn select(d:&mut Desk,section:&str,i:usize){
    let response=d.context.read_response(Id::new(("touch-grid",section,i))).expect(section);
    let r=response.interact_rect;
    assert!(r.is_positive(),"{section} {i} clipped at {:?}",response.rect);
    assert!(!d.in_canvas(r.center()));
    tap(d,r.center(),Source::Pen);
}

#[test]
fn tablet_lasso_opens_all_selection_tools_and_tools_starts_with_vector(){
    let mut d=desk(Mode::Tablet);
    let rev=d.editor.revision();
    tap(&mut d,pos2(235.,28.),Source::Finger);
    assert!(d.shell.tray.is(Page::Selection));
    assert_eq!(d.selection_tool_id(),None);
    select(&mut d,"创建选区",5);
    assert_eq!(d.selection_tool_id(),Some(331));
    assert!(!d.shell.tray.open());
    tap(&mut d,pos2(329.,28.),Source::Pen);
    assert!(d.shell.tray.is(Page::Tools));
    let entries=pad::tools(&d);
    assert!(matches!(entries[0].action,Action::Command(285)));
    assert_eq!(entries.len(),41);
    select(&mut d,"全部工具",1);
    assert_eq!(d.tool_id(),261);
    assert_eq!(d.editor.revision(),rev);
}

#[test]
fn sketch_uses_independent_palettes_and_closing_on_the_canvas_never_lays_down_a_dab(){
    let mut d=desk(Mode::Sketch);
    let rev=d.editor.revision();
    tap(&mut d,pos2(1110.,26.),Source::Finger);
    assert!(d.shell.tray.is(Page::Draw));
    select(&mut d,"对称",0);
    assert_eq!(d.shell.options.symmetry,Symmetry::X);
    assert!(!d.shell.tray.open());
    tap(&mut d,pos2(1158.,26.),Source::Finger);
    assert!(d.shell.tray.is(Page::Edit));
    select(&mut d,"选择",6);
    assert_eq!(d.selection_tool_id(),Some(328));
    tap(&mut d,pos2(1251.,26.),Source::Pen);
    assert!(d.shell.tray.is(Page::More));
    select(&mut d,"工作台",4);
    assert!(d.shell.tray.is(Page::Actions));
    tap(&mut d,pos2(410.,283.),Source::Pen);
    assert!(!d.shell.tray.open());
    assert_eq!(d.editor.revision(),rev);
    assert!(d.input.contact.is_none()&&!d.editor.drawing());
}

#[test]
fn actions_follow_the_original_groups_and_new_layer_is_a_real_edit(){
    let mut d=desk(Mode::Tablet);
    tap(&mut d,pos2(141.,28.),Source::Pen);
    let card=|d:&Desk,code:u16|d.context.read_response(Id::new(("pad-action",code))).map(|r|r.rect);
    let import=card(&d,3).unwrap();
    let save=card(&d,6).unwrap();
    assert!(import.right() < save.left() && import.top()==save.top());
    assert!(import.height()>=41.);
    for (tab,id) in [(3,58),(5,348),(4,100)]{
        let r=d.context.read_response(Id::new(("pad-group",tab as usize))).unwrap().rect;
        tap(&mut d,r.center(),Source::Finger);
        assert!(card(&d,id).is_some());
        assert!(card(&d,373).is_none());
    }
    let layers=d.editor.doc().layers.len();
    let new=card(&d,110).unwrap();
    tap(&mut d,new.center(),Source::Pen);
    assert!(!d.shell.tray.open());
    assert_eq!(d.editor.doc().layers.len(),layers+1);
    assert_eq!(d.editor.revision(),1);
}

#[test]
fn flipping_the_rail_does_not_move_panels_or_change_left_handed_settings(){
    for mode in [Mode::Tablet,Mode::Float]{
        let mut d=desk(mode);
        for hand in [false,true]{
            d.controls.left_handed=hand;
            d.shell.options.slider_right=None;
            d.shell.options.floating=None;
            assert_eq!(d.slider_right(),hand);
            d.tray_run(Action::TraySide);
            assert_eq!(d.slider_right(),!hand);
            assert_eq!(d.controls.left_handed,hand);
            d.shell.options.floating=Some([0.87,0.22]);
            assert!(d.slider_right());
            d.flip_slider_side();
            assert_eq!(d.shell.options.floating,None);
            assert!(!d.slider_right());
            assert_eq!(d.controls.left_handed,hand);
        }
    }
}

#[test]
fn no_detached_palette_survives_a_layout_switch_and_palette_bounds_follow_rotation(){
    let mut d=desk(Mode::Float);
    tap(&mut d,pos2(148.,35.),Source::Pen);
    assert!(d.shell.tray.is(Page::Actions));
    d.choose_layout(Mode::Desktop);
    assert!(!d.shell.tray.open());
    for (w,h) in [(1280.,800.),(412.,835.),(735.,355.),(300.,430.)]{
        let s=Rect::from_min_size(Pos2::ZERO,vec2(w,h));
        for mode in [Mode::Float,Mode::Tablet,Mode::Sketch]{
            for page in [Page::More,Page::Selection,Page::View,Page::Tools]{
                let (p,x,y)=placement(s,mode,page);
                assert!(s.contains(p)&&s.contains(p+vec2(x,y)));
            }
        }
    }
}

impl Desk{
    pub(crate) fn menu_example(&mut self,k:u8){
        let page=match k{
            0|5=>Page::Selection,
            1=>Page::Actions,
            2=>Page::Draw,
            3=>Page::Edit,
            4=>Page::More,
            6=>Page::View,
            _=>Page::Tools,
        };
        self.toggle_tray(page);
    }
}
