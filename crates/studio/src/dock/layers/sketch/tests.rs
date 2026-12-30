use super::*;
use crate::Event;
use egui::{Id,Vec2};
mod names;

fn frame(d: &mut Desk) {
    let _ = d.run(Duration::from_secs_f64(d.now + 0.016));
}

fn settle(d: &mut Desk) {
    for _ in 0..3 { frame(d); }
}

fn desk() -> Desk {
    let mut d = Desk::new(Default::default(), true, None);
    d.gallery.open = false;
    d.ppp = 2.;
    d.size = [2560,1600];
    d.choose_layout(Mode::Sketch);
    d.shell.options.rail = true;
    d.shell.layer_strip = true;
    d.panel = false;
    d.editor.add_layer().unwrap();
    settle(&mut d);
    d
}

fn send(d:&mut Desk, source:Source, p:Pos2, phase:Phase, t:u64) {
    d.event(Event::Pointer(Pointer {
        phase,source,id:7,time_us:t,x:p.x*d.ppp,y:p.y*d.ppp,
        tilt_x:0.,tilt_y:0.,azimuth:0.,pressure:0.54,
        buttons:u32::from(matches!(phase,Phase::Down|Phase::Move)),
    }));
}

fn tap(d:&mut Desk,p:Pos2) {
    let t=(d.now*1e6) as u64;
    send(d,Source::Finger,p,Phase::Down,t);
    frame(d);
    send(d,Source::Finger,p,Phase::Up,t+21_000);
    settle(d);
}

fn open(d:&mut Desk) {
    let id=d.editor.doc().active;
    let thumb=d.dock.layers.touch.rows.iter().find(|r|r.id==id).unwrap().thumb;
    tap(d,thumb.center());
    assert!(d.dock.layers.sketch.card_for(id) && !d.panel && !d.dock.layers.options_open);
}

fn bounds(d:&Desk) -> Rect {
    d.context.data_mut(|m|m.get_temp(Id::new("sketch-layer-card-frame"))).unwrap()
}

fn amount_row(d:&Desk,name:&str) -> Rect {
    d.context.data_mut(|m|m.get_temp(Id::new(("sketch-adjust",name)))).unwrap()
}

fn scroll(d:&Desk) -> (Rect,f32,f32) {
    d.context.data_mut(|m|m.get_temp(Id::new("sketch-layer-scroll"))).unwrap()
}

fn detail(d:&Desk,name:&str) -> Rect {
    d.context.data_mut(|m|m.get_temp::<(Rect,bool)>(Id::new(("sketch-detail-cell",name)))).unwrap().0
}

#[test]
fn all_extended_rows_fit_on_a_tablet_and_short_screens_can_page_both_ways() {
    let mut d=desk();
    d.sketch_layer_example(true);
    for (w,h) in [(1280,800),(800,1280),(412,915),(720,384)] {
        d.size=[w*2,h*2];
        settle(&mut d);
        let top=amount_row(&d,"不透明度");
        let fill=amount_row(&d,"填充不透明度");
        let first=detail(&d,"快速导出");
        let last=detail(&d,"删除图层");
        let (body,max,_)=scroll(&d);
        assert!(top.bottom()+2.<=fill.top()&&fill.bottom()+2.<=first.top(),
            "sliders intersected: {top:?}, {fill:?}, {first:?}");
        assert!(body.bottom()<bounds(&d).bottom()-46.);
        if h>=800 {
            assert!(max<=1.&&body.contains_rect(last)&&body.contains_rect(top),
                "clipped detail {last:?} in {body:?} by {max} points at {w}x{h}");
            continue;
        }
        assert!(max>0.);
        let page=|d:&mut Desk,label:&str|{
            let r=d.context.data_mut(|m|m.get_temp::<Rect>(Id::new(("sketch-layer-scroll",label)))).unwrap();
            assert!(r.top()>scroll(d).0.bottom() && bounds(d).contains_rect(r));
            tap(d,r.center());
        };
        let revision=d.editor.revision();
        for _ in 0..4 {
            let (_,extent,offset)=scroll(&d);
            if offset>=extent-1.{break;}
            page(&mut d,"下一页");
            assert!(scroll(&d).2>offset);
        }
        assert!(scroll(&d).0.contains_rect(detail(&d,"删除图层")));
        let before=scroll(&d).2;
        page(&mut d,"上一页");
        assert!(scroll(&d).2<before);
        assert_eq!(d.editor.revision(),revision);
    }
}

#[test]
fn layer_sliders_scroll_or_cancel_without_change_and_commit_only_one_undo() {
    for (name,fill) in [("不透明度",false),("填充不透明度",true)] {
        let mut d=desk();
        d.editor.edit("高精度原值",|doc|{
            doc.active_mut().opacity=60_111;
            doc.active_mut().fill_opacity=57_109;
            Ok(())
        }).unwrap();
        d.sketch_layer_example(fill);
        settle(&mut d);
        let row=amount_row(&d,name);
        let at=pos2(row.center().x,row.bottom()-16.);
        let revision=d.editor.revision();
        let values=|d:&Desk| {
            let l=d.editor.doc().active_layer();
            (l.opacity,l.fill_opacity)
        };
        let drag=|d:&mut Desk,delta:Vec2,end:Phase| {
            let t=(d.now*1e6) as u64;
            send(d,Source::Finger,at,Phase::Down,t);
            frame(d);
            send(d,Source::Finger,at+delta,Phase::Move,t+11_000);
            frame(d);
            assert_eq!(d.editor.revision(),revision);
            send(d,Source::Finger,at+delta,end,t+31_000);
            settle(d);
        };
        drag(&mut d,vec2(-2.,-16.),Phase::Up);
        assert_eq!(d.editor.revision(),revision);
        drag(&mut d,vec2(-32.,1.),Phase::Cancel);
        assert_eq!(values(&d),(60_111,57_109));
        assert!(d.dock.layers.scrub.is_none());
        d.sketch_layer_example(fill);
        settle(&mut d);
        drag(&mut d,vec2(-32.,1.),Phase::Up);
        let (opacity,fill_opacity)=values(&d);
        if fill {
            assert_eq!(opacity,60_111);
            assert!(fill_opacity<32_768);
        } else {
            assert_eq!(fill_opacity,57_109);
            assert!(opacity<32_768);
        }
        d.undo();
        assert_eq!(values(&d),(60_111,57_109));
    }
}

fn button(d:&Desk,n:usize) -> (Rect,bool) {
    d.context.data_mut(|m|m.get_temp(Id::new(("sketch-layer-cell",n)))).unwrap()
}

#[test]
fn opacity_cannot_cross_a_revision_or_changed_panel_position() {
    for new_revision in [false,true] {
        let mut d=desk();
        open(&mut d);
        let row=amount_row(&d,"不透明度");
        let at=pos2(row.center().x,row.bottom()-16.);
        let to=at-vec2(40.,1.);
        send(&mut d,Source::Finger,at,Phase::Down,1);
        frame(&mut d);
        send(&mut d,Source::Finger,to,Phase::Move,10_001);
        frame(&mut d);
        assert!(d.dock.layers.sketch.press.is_some());
        if new_revision {
            d.editor.edit("异步编辑",|doc|{doc.active_mut().opacity=53_217; Ok(())}).unwrap();
        } else {
            d.controls.left_handed=!d.controls.left_handed;
        }
        let revision=d.editor.revision();
        settle(&mut d);
        send(&mut d,Source::Finger,to,Phase::Up,40_000);
        settle(&mut d);
        assert!(d.dock.layers.sketch.card.is_none());
        assert_eq!(d.editor.revision(),revision);
        assert_eq!(d.editor.doc().active_layer().opacity,if new_revision{53_217}else{65535});
    }
}

#[test]
fn add_is_one_release_only_and_a_real_hold_shows_a_hint_instead() {
    for source in [Source::Finger,Source::Pen] {
        let mut d=desk();
        let start=d.editor.doc().layers.len();
        let add=d.dock.layers.sketch.hit.unwrap().bounds.center();
        send(&mut d,source,add,Phase::Down,21_000);
        assert!(d.dock.layers.sketch.add.is_some() && d.input.ui.is_none());
        send(&mut d,source,add,Phase::Up,440_999);
        settle(&mut d);
        assert_eq!(d.editor.doc().layers.len(),start+1);
        send(&mut d,source,add,Phase::Down,500_000);
        send(&mut d,source,add,Phase::Up,920_000);
        assert_eq!(d.editor.doc().layers.len(),start+1);
        send(&mut d,source,add,Phase::Down,1_000_000);
        d.dock.layers.sketch.add.as_mut().unwrap().elapsed-=Duration::from_secs(1);
        frame(&mut d);
        assert!(d.dock.layers.sketch.add.unwrap().held);
        send(&mut d,source,add,Phase::Up,1_020_000);
        send(&mut d,source,add,Phase::Down,1_200_000);
        send(&mut d,source,add+vec2(0.,13.),Phase::Move,1_210_000);
        send(&mut d,source,add,Phase::Up,1_220_000);
        send(&mut d,source,add,Phase::Down,1_300_000);
        send(&mut d,source,add,Phase::Cancel,1_310_000);
        send(&mut d,source,add,Phase::Down,1_400_000);
        d.size=[1600,2560];
        settle(&mut d);
        send(&mut d,source,add,Phase::Up,1_490_000);
        assert_eq!(d.editor.doc().layers.len(),start+1);
        assert!(d.dock.layers.sketch.add.is_none() && !d.editor.drawing());
    }
}

#[test]
fn a_second_finger_cannot_steal_a_thumbnail_or_leave_a_stuck_add_button() {
    let mut d=desk();
    let n=d.editor.doc().layers.len();
    let add=d.dock.layers.sketch.hit.unwrap().bounds.center();
    let row=d.dock.layers.touch.rows.iter().find(|r|r.id!=PAPER && r.id!=d.editor.doc().active).copied().unwrap();
    let second=|d:&mut Desk, phase,t| d.event(Event::Pointer(Pointer{
        id:99,source:Source::Finger,phase,time_us:t,x:add.x*d.ppp,y:add.y*d.ppp,
        buttons:1,tilt_x:0.,tilt_y:0.,azimuth:0.,pressure:1.,
    }));
    send(&mut d,Source::Finger,row.thumb.center(),Phase::Down,1);
    second(&mut d,Phase::Down,2);
    assert!(d.dock.layers.sketch.add.is_none());
    send(&mut d,Source::Finger,row.thumb.center(),Phase::Up,3);
    second(&mut d,Phase::Up,4);
    assert_eq!(d.editor.doc().active,row.id);
    assert_eq!(d.editor.doc().layers.len(),n);
    settle(&mut d);
    send(&mut d,Source::Finger,add,Phase::Down,10);
    assert!(d.dock.layers.sketch.add.is_some());
    send(&mut d,Source::Finger,pos2(f32::NAN,1.),Phase::Up,20);
    assert!(d.dock.layers.sketch.add.is_none());
    send(&mut d,Source::Finger,add,Phase::Down,30);
    send(&mut d,Source::Finger,add,Phase::Up,40);
    assert_eq!(d.editor.doc().layers.len(),n+1);
}

#[test]
fn nine_actions_survive_rotation_and_lock_out_destructive_changes() {
    let mut d=desk();
    open(&mut d);
    let before=d.editor.doc().layers.len();
    let lock=button(&d,3).0.center();
    tap(&mut d,lock);
    assert!(d.editor.doc().active_layer().locked);
    let revision=d.editor.revision();
    for i in [2,4,5,6,8] {
        let (b,enabled)=button(&d,i);
        assert!(!enabled);
        tap(&mut d,b.center());
    }
    assert_eq!(d.editor.revision(),revision);
    assert_eq!(d.editor.doc().layers.len(),before);
    tap(&mut d,lock);
    assert!(!d.editor.doc().active_layer().locked);
    for (w,h) in [(1024,640),(800,1280),(412,915),(915,412),(600,960),(1280,800)] {
        for left in [false,true] {
            d.size=[2*w,2*h];
            d.controls.left_handed=left;
            settle(&mut d);
            let rect=bounds(&d);
            assert!(d.context.screen_rect().contains_rect(rect));
            assert!(!rect.intersects(d.dock.layers.sketch.hit.unwrap().bounds));
            for n in 0..9 {
                let hit=button(&d,n).0;
                assert!(rect.contains_rect(hit) && hit.height()>=49.,"grid {n} at {w}×{h}: {hit:?} {rect:?}");
            }
        }
    }
    let more=bounds(&d).right_bottom()-vec2(28.,25.);
    tap(&mut d,more);
    assert!(d.dock.layers.sketch.card.unwrap().page==Page::More);
    let back=bounds(&d).right_bottom()-vec2(28.,25.);
    tap(&mut d,back);
    assert!(d.dock.layers.sketch.card.unwrap().page==Page::Quick);
    let close=bounds(&d).left_bottom()+vec2(28.,-25.);
    tap(&mut d,close);
    assert!(d.dock.layers.sketch.card.is_none());
}

#[test]
fn deletion_requires_confirmation_and_the_same_project_revision() {
    let mut d=desk();
    open(&mut d);
    let before=d.editor.doc().layers.len();
    let target=d.editor.doc().active;
    let (remove,enabled)=button(&d,5);
    assert!(enabled);
    tap(&mut d,remove.center());
    let (cancel,confirm):(Rect,Rect)=d.context.data_mut(|m|
        m.get_temp(Id::new("sketch-delete-prompt"))).unwrap();
    assert_eq!(d.editor.doc().layers.len(),before);
    tap(&mut d,cancel.center());
    assert!(d.dock.layers.sketch.card.unwrap().page==Page::Quick);
    tap(&mut d,remove.center());
    d.editor.edit("模拟并行修改",|doc|{doc.active_mut().name="新名称".into();Ok(())}).unwrap();
    settle(&mut d);
    assert!(d.dock.layers.sketch.card.is_none());
    assert_eq!(d.editor.doc().active,target);
    open(&mut d);
    tap(&mut d,remove.center());
    tap(&mut d,confirm.center());
    assert_eq!(d.editor.doc().layers.len(),before-1);
    assert!(d.editor.doc().layer(target).is_none());
    d.undo();
    assert!(d.editor.doc().layer(target).is_some());
}

#[test]
fn quick_pixels_and_detailed_mask_actions_select_exact_native_alpha() {
    for mask in [false,true] {
        let mut d=desk();
        d.editor.edit("合成像素和蒙版",|doc|{
            let w=doc.width;
            let layer=doc.active_mut();
            layer.pixels.row_mut(15,23,w)[0]=[0,0,0,21845];
            let mut tiles=mousedraw_canvas::Tiles::default();
            tiles.row_mut(26,18,w)[0]=[0,0,0,30011];
            layer.mask=Some(tiles);
            layer.mask_default=0;
            Ok(())
        }).unwrap();
        let target=d.editor.doc().active;
        settle(&mut d);
        open(&mut d);
        let control=if mask{
            let more=bounds(&d).right_bottom()-vec2(28.,25.);
            tap(&mut d,more);
            let (r,enabled):(Rect,bool)=d.context.data_mut(|m|
                m.get_temp(Id::new(("sketch-detail-cell","蒙版选区")))).unwrap();
            assert!(enabled&&bounds(&d).contains_rect(r));
            r.center()
        }else{button(&d,7).0.center()};
        tap(&mut d,control);
        let start=Instant::now();
        while d.selections.busy(){
            d.tick_selection();
            assert!(start.elapsed()<Duration::from_secs(10),"{}",d.message);
            std::thread::sleep(Duration::from_millis(1));
        }
        let doc=d.editor.doc();
        assert!(d.dock.layers.sketch.card.is_none() && doc.active==target && !doc.edit_mask);
        let selected=doc.selection.as_ref().unwrap();
        assert_eq!(selected.value(15,23),if mask{0}else{21845});
        assert_eq!(selected.value(26,18),if mask{30011}else{0});
    }
}

#[test]
fn expanded_properties_keep_the_footer_reachable_on_both_sides_after_rotation() {
    let mut d=desk();
    d.sketch_layer_example(true);
    for (w,h) in [(320,690),(412,915),(915,412),(720,384),(800,1280)] {
        for left in [true,false] {
            d.size=[w*2,h*2];
            d.controls.left_handed=left;
            settle(&mut d);
            let r=bounds(&d);
            assert!(d.context.screen_rect().contains_rect(r) && !r.intersects(d.dock.layers.sketch.hit.unwrap().bounds));
            assert!(d.dock.layers.sketch.card.unwrap().page==Page::More);
            let back=r.right_bottom()-vec2(28.,25.);
            tap(&mut d,back);
            assert!(d.dock.layers.sketch.card.unwrap().page==Page::Quick);
            let more=bounds(&d).right_bottom()-vec2(28.,25.);
            tap(&mut d,more);
            assert!(d.dock.layers.sketch.card.unwrap().page==Page::More);
        }
    }
}

#[test]
fn both_display_modes_are_only_temporary_and_disappear_on_focus_loss() {
    let mut d=desk();
    for full in [false,true] {
        d.sketch_layer_example(full);
        settle(&mut d);
        assert!(d.dock.layers.sketch.card.is_some());
        assert!(d.context.screen_rect().contains_rect(bounds(&d)));
        d.event(Event::Focus(false));
        assert!(d.dock.layers.sketch.card.is_none());
        d.event(Event::Focus(true));
    }
}
