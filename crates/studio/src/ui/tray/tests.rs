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
    assert!(save.bottom() <= import.top() && save.left()==import.left());
    assert!(import.height()>=41.);
    let group=|d:&Desk,i:usize|d.context.read_response(Id::new(("pad-group",i))).unwrap().rect;
    assert!(group(&d,0).right()<=save.left());
    assert!(group(&d,1).top()>=group(&d,0).bottom());
    for (tab,id) in [(3,58),(5,348),(4,100)]{
        let r=d.context.read_response(Id::new(("pad-group",tab as usize))).unwrap().rect;
        tap(&mut d,r.center(),Source::Finger);
        assert!(card(&d,id).is_some());
        assert!(card(&d,373).is_none());
    }
    let layers=d.editor.doc().layers.len();
    let common=group(&d,0);
    tap(&mut d,common.center(),Source::Finger);
    let new=card(&d,110).unwrap();
    tap(&mut d,new.center(),Source::Pen);
    assert!(!d.shell.tray.open());
    assert_eq!(d.editor.doc().layers.len(),layers+1);
    assert_eq!(d.editor.revision(),1);
}

#[test]
fn pinning_routes_only_the_exposed_canvas_to_ink_and_close_restores_normal_dismissal(){
    for page in [Page::Actions,Page::Selection] {
        let mut d=desk(Mode::Tablet);
        d.toggle_tray(page);
        for _ in 0..4{frame(&mut d);}
        let button=|d:&Desk,pin:bool|d.context.read_response(Id::new(("pad-header",page,pin))).unwrap().interact_rect;
        let pin=button(&d,true);
        assert!(pin.is_positive());
        let canvas=d.view.rect.center();
        assert!(!d.in_canvas(canvas));
        tap(&mut d,pin.center(),Source::Finger);
        assert!(d.shell.tray.pinned && d.in_canvas(canvas));
        assert!(!d.in_canvas(pin.center()));
        let before=d.editor.revision();
        let close=button(&d,false);
        tap(&mut d,close.center(),Source::Pen);
        assert!(!d.shell.tray.open() && !d.shell.tray.pinned);
        assert_eq!(d.editor.revision(),before);
    }
}

#[test]
fn tablet_panel_controls_stay_inside_small_and_rotated_workspaces(){
    for page in [Page::Selection,Page::Actions] {
        let mut d=desk(Mode::Tablet);
        d.toggle_tray(page);
        for size in [[1280,800],[384,735],[735,310],[300,435],[800,1280]] {
            d.size=size;
            for _ in 0..4{frame(&mut d);}
            let ctx=&d.context;
            let close=ctx.read_response(Id::new(("pad-header",page,false))).unwrap().interact_rect;
            let foot=if page==Page::Actions{Id::new("pad-edit-favorites")}else{Id::new(("pad-action",177u16))};
            let footer=ctx.read_response(foot).unwrap().interact_rect;
            let rail=if page==Page::Actions{"pad-group"}else{"pad-selection-group"};
            let first=ctx.read_response(Id::new((rail,0usize))).unwrap().interact_rect;
            for r in [close,footer,first]{
                assert!(r.is_positive() && ctx.screen_rect().contains_rect(r),"{size:?} {page:?} {r:?}");
            }
            assert!(close.bottom()<=first.top() && first.right()<=footer.left());
        }
    }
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
            0|5|8=>Page::Selection,
            1=>Page::Actions,
            2=>Page::Draw,
            3=>Page::Edit,
            4=>Page::More,
            6=>Page::View,
            _=>Page::Tools,
        };
        self.toggle_tray(page);
        if k==8{
            self.shell.tray.selection_category=1;
            self.shell.tray.submenu=Some((271,strip::SELECT));
        }
    }
}

#[test]
fn selection_submenus_are_interactive_and_never_forward_a_pen_down_to_the_canvas(){
    for mode in [Mode::Tablet, Mode::Float] {
        let mut d=desk(mode);
        d.toggle_tray(Page::Selection);
        for _ in 0..4{frame(&mut d);}
        let rect=|d:&Desk,key:&'static str,id:u16|{
            let hit=d.context.read_response(Id::new((key,id))).unwrap();
            assert!(hit.interact_rect.is_positive(),"{key} {id} clipped");
            hit.interact_rect
        };
        let before=d.editor.revision();
        let off=rect(&d,"pad-action",177);
        tap(&mut d,off.center(),Source::Finger);
        assert!(d.shell.tray.is(Page::Selection));
        assert_eq!(d.editor.revision(),before);
        let group=d.context.read_response(Id::new(("pad-selection-group",1usize))).unwrap().interact_rect;
        tap(&mut d,group.center(),Source::Finger);
        let parent=rect(&d,"pad-action",271);
        tap(&mut d,parent.center(),Source::Pen);
        assert_eq!(d.selection_tool_id(),None);
        assert!(d.shell.tray.submenu.is_some());
        let ellipse=rect(&d,"pad-sub",328);
        assert!(!d.in_canvas(ellipse.center()));
        tap(&mut d,ellipse.center(),Source::Pen);
        assert_eq!(d.selection_tool_id(),Some(328));
        assert!(d.shell.tray.submenu.is_none()&&!d.shell.tray.open());
        assert!(d.input.contact.is_none()&&!d.editor.drawing());
        assert_eq!(d.editor.revision(),before);
    }
}

#[test]
fn selection_cards_use_the_active_document_and_previous_selection(){
    let mut d=desk(Mode::Tablet);
    let card=|code|Entry::cmd("",Icon::ChevronRight,code);
    assert!(!card(177).enabled(&d)&&!card(178).enabled(&d));
    assert!(!card(179).enabled(&d)&&!card(200).enabled(&d));
    assert!(d.run_command(176));
    assert!(card(177).enabled(&d)&&card(179).enabled(&d)&&card(200).enabled(&d));
    assert!(d.run_command(177));
    assert!(!card(177).enabled(&d)&&card(178).enabled(&d));
    assert!(d.run_command(178));
    assert!(d.editor.doc().selection.is_some());
    assert!(card(205).active(&d));
    d.run_command(205);
    assert!(!card(205).active(&d));
}

#[test]
fn open_cascade_stays_anchored_after_width_changes_without_replaying_input(){
    let mut d=desk(Mode::Tablet);
    d.menu_example(8);
    let revision=d.editor.revision();
    for width in [1280,384,1130] {
        d.size=[width,800];
        for _ in 0..5 { frame(&mut d); }
        let parent=d.context.read_response(Id::new(("pad-action",271u16))).unwrap().interact_rect;
        let child=d.context.read_response(Id::new(("pad-sub",328u16))).unwrap().interact_rect;
        assert!(parent.is_positive() && child.is_positive(),"{width}: {parent:?} {child:?}");
        assert!(d.context.screen_rect().contains_rect(child));
        if width>800 {
            assert!((child.left()-parent.right()-10.).abs()<=2.,"{parent:?} {child:?}");
        }
        assert!(!d.in_canvas(child.center()));
        assert_eq!(d.editor.revision(),revision);
    }
}
