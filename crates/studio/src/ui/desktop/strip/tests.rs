use super::*;
use crate::{Event,Phase,Pointer,Source};
use egui::{Modifiers,Pos2};
use std::time::Duration;

fn frame(d:&mut Desk){
    let _=d.run(Duration::from_secs_f64(d.now+1./120.));
}
fn desk(size:[u32;2])->Desk{
    let mut d=Desk::new(Default::default(),false,None);
    d.size=size;
    d.choose_layout(Mode::Desktop);
    d.panel=true;
    for _ in 0..4{frame(&mut d);}
    d
}
fn response(d:&Desk,id:egui::Id)->Rect{
    let hit=d.context.read_response(id).unwrap_or_else(||panic!("missing {id:?}"));
    assert!(hit.interact_rect.is_positive(),"clipped {id:?} at {:?}",hit.rect);
    hit.interact_rect
}
fn send(d:&mut Desk,p:Pos2,phase:Phase,buttons:u32){
    d.event(Event::Pointer(Pointer{
        source:Source::Mouse,id:2,phase,x:p.x*d.ppp,y:p.y*d.ppp,
        time_us:(d.now*1_000_000.)as u64,buttons,pressure:1.,
        tilt_x:0.,tilt_y:0.,azimuth:0.,
    }));
}
fn click(d:&mut Desk,p:Pos2,buttons:u32){
    for (phase,button) in [(Phase::Hover,0),(Phase::Down,buttons),(Phase::Up,0)]{
        send(d,p,phase,button);
        frame(d);
    }
    frame(d);
    frame(d);
}
fn tool(d:&mut Desk,code:u16,buttons:u32){
    let p=response(d,button_id(code)).center();
    click(d,p,buttons);
}

#[test]
fn every_group_opens_from_its_real_button_and_does_not_mark_the_sheet(){
    let mut d=desk([1536,970]);
    let revision=d.editor.revision();
    for (slot,choice) in [(261,244),(271,329),(328,330),(272,332),(273,334),(271,338)]{
        let prev=d.tool_id();
        tool(&mut d,slot,2);
        assert_eq!(d.tool_id(),prev);
        for &id in group(slot){
            let item=response(&d,option_id(id));
            assert!(!d.in_canvas(item.center()),"unprotected menu row {id}");
        }
        let p=response(&d,option_id(choice)).center();
        click(&mut d,p,1);
        assert_eq!(d.tool_id(),choice,"from {slot}");
        assert_eq!(d.editor.revision(),revision);
        assert!(!d.editor.drawing()&&d.input.contact.is_none());
    }
}
#[test]
fn alt_picker_cycles_all_five_tools_and_normal_click_restores_the_dropper(){
    let mut d=desk([1280,800]);
    for expected in [261,243,244,245,246,261,243]{
        d.event(Event::Modifiers(Modifiers{alt:true,..Default::default()}));
        tool(&mut d,261,1);
        assert_eq!(d.tool_id(),expected);
        assert_eq!(active_slot(expected),261);
    }
    d.event(Event::Modifiers(Modifiers::NONE));
    tool(&mut d,261,1);
    assert_eq!(d.tool_id(),261);
    assert_eq!(active_slot(332),272);
    assert_eq!(active_slot(333),273);
    assert_eq!(active_slot(328),328);
}
#[test]
fn repeated_brush_click_and_overlapping_swatches_use_the_desktop_side_palette(){
    let mut d=desk([1440,880]);
    let revision=d.editor.revision();
    tool(&mut d,260,1);
    tool(&mut d,259,1);
    assert!(!d.brush_open);
    tool(&mut d,259,1);
    assert!(d.brush_open);
    let fg=response(&d,swatch_id(true));
    let bg=response(&d,swatch_id(false));
    click(&mut d,bg.right_bottom()-vec2(3.,3.),1);
    assert_eq!(d.dock.color_target(),Some(true));
    assert!(!d.brush_open&&!d.shell.palette);
    click(&mut d,fg.intersect(bg).center(),1);
    assert_eq!(d.dock.color_target(),Some(false));
    assert!(!d.shell.palette);
    assert_eq!(d.editor.revision(),revision);
}
#[test]
fn rail_fits_short_and_portrait_screens_and_exposes_the_last_pair_by_scrolling(){
    let mut d=desk([1280,720]);
    let before=response(&d,swatch_id(true));
    let p=response(&d,button_id(261)).center();
    for _ in 0..3{
        d.event(Event::Scroll{x:p.x,y:p.y,dx:0.,dy:-410.});
        for _ in 0..28 {frame(&mut d);}
    }
    assert_eq!(before,response(&d,swatch_id(true)));
    for code in [285,319]{
        let r=response(&d,button_id(code));
        assert!(r.bottom()<=before.top());
    }
    let d=desk([720,600]);
    assert_eq!(d.view.rect.left(),52.);
    let brush=response(&d,button_id(259));
    let eraser=response(&d,button_id(260));
    assert!(brush.bottom()<eraser.top());
    assert_eq!(brush.height(),32.);
    let d=desk([899,720]);
    assert_eq!(d.view.rect.left(),81.);
}
#[test]
fn auto_fit_keeps_the_entire_sheet_in_front_of_the_temporary_panel(){
    let mut d=desk([720,600]);
    let original=d.shell.options.clone();
    for left in [false,true]{
        d.controls.left_handed=left;
        d.view.fit();
        for _ in 0..3{frame(&mut d);}
        let free=d.fitted_desktop(d.view.rect);
        assert_ne!(free,d.view.rect);
        let a=d.view.screen(egui::Pos2::ZERO);
        let b=d.view.screen(d.view.size.to_pos2());
        assert!(free.contains(a)&&free.contains(b),"{free:?} {a:?} {b:?}");
        let p=free.center();
        d.view.gesture(p,p+egui::vec2(29.,0.),1.35,0.);
        let prior=d.view;
        d.panel=false;
        frame(&mut d);
        assert_eq!((prior.pan,prior.zoom),(d.view.pan,d.view.zoom));
        d.panel=true;
    }
    assert_eq!(d.shell.options,original);
}

#[test]
fn resizing_does_not_replace_the_desktop_or_mutate_its_saved_dock(){
    let mut d=desk([1350,820]);
    let pref=d.shell.options.clone();
    let panel=d.view.rect;
    for (w,h) in [(720,600),(385,790),(632,504),(1350,820)]{
        d.size=[w,h];
        for _ in 0..3{frame(&mut d);}
        assert_eq!(d.shell.active_layout,Mode::Desktop);
        assert!(d.view.rect.width()>=250.);
        assert_eq!(pref,d.shell.options);
        if w<740{
            assert_eq!(d.desktop_overlay(),w>=h);
            let fg=response(&d,swatch_id(true));
            assert!(fg.top()>response(&d,button_id(259)).bottom());
        }
    }
    assert_eq!(panel,d.view.rect);
}

impl Desk{
    pub(crate) fn strip_example(&mut self,slot:u16,frame:u64){
        if frame==5{self.run_command(if slot==261{244}else{332});}
        if (6..=8).contains(&frame){
            let p=response(self,button_id(slot)).center();
            let (phase,buttons)=match frame{6=>(Phase::Hover,0),7=>(Phase::Down,2),_=>(Phase::Up,0)};
            send(self,p,phase,buttons);
        }
        if frame==14{
            for &id in group(slot){response(self,option_id(id));}
        }
    }
}

fn footer(d: &Desk, name: &str) -> Rect {
    let r = response(d, egui::Id::new(("desktop-status", name)));
    assert!(!d.in_canvas(r.center()));
    assert!(r.left() >= 0. && r.right() <= d.size[0] as f32 / d.ppp);
    r
}

#[test]
fn actual_footer_routes_dimensions_and_channel_exit_at_different_widths() {
    for width in [390, 635, 744, 920, 1370] {
        let mut d = desk([width, 800]);
        let revision = d.editor.revision();
        d.message = "未关闭的提示不会覆盖保存与通道".repeat(40);
        for code in [362, 364, 204] {
            assert!(d.run_command(code));
            for _ in 0..3 { frame(&mut d); }
            assert!(d.selections.special_view());
            let exit = footer(&d, "mode");
            let save = footer(&d, "save");
            assert!(save.right() <= exit.left(), "width={width}");
            click(&mut d, exit.center(), 1);
            assert!(!d.selections.special_view(), "width={width} code={code}");
        }
        let size = footer(&d, "size");
        assert!(size.right() <= footer(&d, "save").left());
        click(&mut d, size.center(), 1);
        assert!(d.geometry.page_open(), "size shortcut missing at {width}");
        assert_eq!(revision, d.editor.revision());
    }
}

#[test]
fn save_failure_is_retryable_in_the_footer_even_with_a_separate_message() {
    let temp = tempfile::tempdir().unwrap();
    let mut d = Desk::new(temp.path().into(), false, None);
    d.gallery.open = false;
    d.size = [1200, 740];
    d.choose_layout(Mode::Desktop);
    for _ in 0..4 { frame(&mut d); }
    d.projects.current.io.failed = Some("写入失败".into());
    d.message = "当前工具选项".into();
    frame(&mut d);
    let save = footer(&d, "save");
    assert!(save.right() <= footer(&d, "message").left());
    click(&mut d, save.center(), 1);
    let start = std::time::Instant::now();
    while d.projects.current.io.writing() && start.elapsed() < Duration::from_secs(10) {
        d.tick_projects();
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(d.projects.current.io.failed.is_none(), "{}", d.message);
    assert!(d.projects.current.base.is_some());
    assert!(d.projects.current.path.as_ref().is_some_and(|file| file.starts_with(temp.path()) && file.is_file()));
}

#[test]
fn options_wheel_reaches_the_last_action_without_zoom_and_each_tool_keeps_its_place() {
    let key = egui::Id::new("desktop-pen-mode");
    for width in [390, 720, 910, 1040] {
        let mut d = desk([width, 755]);
        let zoom = d.view.zoom;
        let brush = d.brush().clone();
        let initial = d.context.read_response(key).unwrap().rect;
        let y = initial.center().y;
        let scroll = |d: &mut Desk, dy: f32| {
            d.event(Event::Scroll { x: 21. * d.ppp, y: y * d.ppp, dx: 0., dy });
            for _ in 0..45 { frame(d); }
        };
        if initial.right() > width as f32 {
            for _ in 0..3 { scroll(&mut d, -535.); }
        }
        let after = d.context.read_response(key).unwrap();
        assert!(after.interact_rect.is_positive(), "width={width} initial={initial:?} after={:?}", after.rect);
        let reached = response(&d, key);
        assert!(reached.width() > 78., "{width} {reached:?}");
        assert_eq!(d.view.zoom, zoom);
        assert_eq!(d.brush(), &brush);
        d.select_tool(Tool::Smudge);
        for _ in 0..3 { frame(&mut d); }
        assert!(d.context.read_response(key).unwrap().rect.right() > width as f32);
        d.select_tool(Tool::Brush);
        for _ in 0..3 { frame(&mut d); }
        let still = response(&d, key);
        assert!((still.left() - reached.left()).abs() < 2.);
        click(&mut d, still.center(), 1);
        assert!(d.catalogue.pen_open, "width={width}");
    }
}

#[test]
fn the_smudge_popover_only_changes_the_four_transport_parameters() {
    let key = |text| egui::Id::new(("smudge-mixture", text));
    for mode in [Mode::Desktop, Mode::Tablet, Mode::Float] {
        let mut d = desk([1280, 800]);
        d.choose_layout(mode);
        let pen = d.brush().clone();
        d.select_tool(Tool::Smudge);
        let revision = d.editor.revision();
        let b = d.brush_mut();
        b.smudge_blur = 0.75;
        b.drag = 0.27;
        b.set_smudge_flow(0.38);
        b.smudge_strength = 0.55;
        b.flow = 0.87;
        b.sample_lower = false;
        for _ in 0..4 { frame(&mut d); }
        for title in ["涂抹混合", "采样可见下层", "重置混合", "关闭混合"] {
            let r = response(&d, key(title));
            assert!(!d.in_canvas(r.center()), "unprotected {mode:?} {title}");
            click(&mut d, r.center(), 1);
            let b = d.brush();
            if title == "采样可见下层" {
                assert!(b.sample_lower);
                assert_eq!(b.smudge_flow(), 0.38);
            }
            if title == "重置混合" || title == "关闭混合" {
                assert_eq!((b.smudge_blur, b.drag, b.smudge_flow(), b.sample_lower), (0., 0.5, 1., false));
            }
            assert_eq!((b.smudge_strength,b.flow), (0.55, 0.87));
        }
        assert!(!d.context.memory(|m| m.any_popup_open()));
        assert_eq!(d.tool, Tool::Smudge);
        d.select_tool(Tool::Brush);
        assert_eq!(d.brush(), &pen);
        assert_eq!(d.editor.revision(), revision);
        assert!(!d.editor.drawing());
    }
}
