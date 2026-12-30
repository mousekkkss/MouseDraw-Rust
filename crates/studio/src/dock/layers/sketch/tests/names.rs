use super::*;

fn header(d:&Desk,label:&str)->Rect {
    d.context.data_mut(|m|m.get_temp(Id::new(("sketch-rail",label)))).unwrap()
}
fn trigger(d:&Desk)->Pos2{
    d.context.data_mut(|m|m.get_temp::<Rect>(Id::new("sketch-layer-trigger"))).unwrap().center()
}
fn row(d:&Desk,id:LayerId)->super::super::super::swipe::Row{
    d.dock.layers.touch.rows.iter().find(|r|r.id==id).copied().unwrap()
}
fn name(d:&Desk,id:LayerId)->Pos2{
    let r=row(d,id);
    pos2((r.thumb.right()+r.eye.left())*0.5,r.body.center().y)
}

#[test]
fn title_opens_a_named_list_first_and_full_management_is_a_separate_click() {
    let mut d=desk();
    let menu=trigger(&d);
    let revision=d.editor.revision();
    tap(&mut d,menu);
    assert!(d.sketch_names_visible()&&!d.panel);
    let id=d.editor.doc().active;
    let target=row(&d,id);
    assert!(!target.thumb.intersects(target.eye)&&target.eye.height()>=38.);
    let gap=name(&d,id);
    assert!(target.body.contains(gap)&&!target.thumb.contains(gap));
    tap(&mut d,gap);
    assert!(d.dock.layers.sketch.card_for(id));
    let strip=d.sketch_strip_bounds(d.context.screen_rect());
    assert!(!strip.intersects(bounds(&d)));
    assert!(d.cancel_layer_drag());
    assert!(!d.dock.layers.sketch.card_for(id)&&d.sketch_names_visible());
    assert!(d.cancel_layer_drag());
    settle(&mut d);
    assert!(!d.sketch_names_visible());
    tap(&mut d,menu);
    let focus=header(&d,"图层独立编辑").center();
    tap(&mut d,focus);
    assert!(d.projects.current.layer_view&&!d.panel);
    tap(&mut d,focus);
    assert!(!d.projects.current.layer_view);
    let manager=header(&d,"完整图层面板").center();
    tap(&mut d,manager);
    assert!(!d.sketch_names_visible()&&d.panel);
    assert_eq!(d.editor.revision(),revision);
}

#[test]
fn a_name_drag_is_reorderable_but_the_separate_visibility_control_only_changes_visibility(){
    let mut d=desk();
    d.editor.add_layer().unwrap();
    d.sketch_strip_example(false);
    settle(&mut d);
    let ids=|d:&Desk|d.editor.doc().layers.iter().map(|l|l.id).collect::<Vec<_>>();
    let before=ids(&d);
    let top=d.editor.doc().active;
    let other=before[0];
    assert_ne!(top,other);
    let visible=d.editor.doc().layer(other).unwrap().visible;
    let eye=row(&d,other).eye.center();
    tap(&mut d,eye);
    assert_ne!(d.editor.doc().layer(other).unwrap().visible,visible);
    assert_eq!(d.editor.doc().active,top);
    let from=name(&d,top);
    let to=name(&d,other);
    for end in [Phase::Cancel,Phase::Up] {
        send(&mut d,Source::Finger,from,Phase::Down,1000);
        send(&mut d,Source::Finger,to,Phase::Move,420_000);
        assert_eq!(ids(&d),before);
        send(&mut d,Source::Finger,to,end,428_000);
        if end==Phase::Cancel{assert_eq!(ids(&d),before);}
        settle(&mut d);
    }
    assert_ne!(ids(&d),before);
    d.undo();
    assert_eq!(ids(&d),before);
    assert_ne!(d.editor.doc().layer(other).unwrap().visible,visible);
}

#[test]
fn attached_palettes_and_brush_shelves_can_change_layers_without_hiding_the_rail(){
    for (palette,left) in [(true,false),(false,true)]{
        let mut d=desk();
        d.controls.left_handed=left;
        d.sketch_strip_example(false);
        settle(&mut d);
        let hot=d.shell.hot.unwrap();
        let at=if palette{hot.button.center()}else{
            hot.toolbar.left_center()+vec2(5.+(hot.toolbar.width()-10.)/12.,0.)
        };
        tap(&mut d,at);
        let key=if palette {"sketch-color-frame"}else{"sketch-brush-frame"};
        for w in [320,384,465,560,752,1280] {
            d.size=[2*w,1632];
            settle(&mut d);
            assert_eq!(d.shell.palette,palette);
            assert_eq!(d.brush_open,!palette);
            let screen=d.context.screen_rect();
            let tools=d.context.data_mut(|m|m.get_temp::<Rect>(Id::new(key))).unwrap();
            assert!(screen.contains_rect(tools)&&tools.width()>=300.,"{tools:?} at {w}");
            assert_eq!(d.sketch_show_strip(screen),w>=374);
            assert_eq!(d.sketch_names_visible(),w>=500);
            if w>=374 {
                let rail=d.sketch_strip_bounds(screen);
                let plus=d.dock.layers.sketch.hit.unwrap();
                assert!(rail.contains_rect(plus.bounds)&&!rail.intersects(tools),"{rail:?} {tools:?}");
            }
        }
        let id=d.editor.doc().layers.iter().find(|l|l.id!=d.editor.doc().active).unwrap().id;
        let n=d.editor.doc().layers.len();
        let title=name(&d,id);
        tap(&mut d,title);
        assert_eq!(d.editor.doc().active,id);
        assert!(!d.editor.drawing()&&d.dock.layers.sketch.card.is_none());
        tap(&mut d,title);
        assert!(!d.shell.palette&&!d.brush_open&&d.dock.layers.sketch.card_for(id));
        assert_eq!(d.editor.doc().layers.len(),n);
    }
}

#[test]
fn reveal_tracks_selection_and_expansion_once_but_never_opposes_a_manual_scroll(){
    let mut d=desk();
    for _ in 0..20 {d.editor.add_layer().unwrap();}
    settle(&mut d);
    let first=d.editor.doc().layers[0].id;
    d.activate_panel_layer(first,true);
    settle(&mut d);
    let active_visible=|d:&Desk|{
        let area=d.sketch_strip_bounds(d.context.screen_rect());
        d.dock.layers.touch.rows.iter().any(|r|r.id==first&&area.contains_rect(r.thumb))
    };
    let bottom=d.dock.layers.touch.offset;
    assert!(bottom>250.&&active_visible(&d));
    let area=d.sketch_strip_bounds(d.context.screen_rect());
    let at=d.dock.layers.touch.rows.iter().find(|r| r.body.contains(area.center())&&r.id!=PAPER)
        .or_else(||d.dock.layers.touch.rows.iter().find(|r|r.id!=PAPER&&area.contains_rect(r.thumb))).unwrap().thumb.center();
    send(&mut d,Source::Finger,at,Phase::Down,1000);
    send(&mut d,Source::Finger,at+vec2(0.,200.),Phase::Move,41_000);
    send(&mut d,Source::Finger,at+vec2(0.,200.),Phase::Up,61_000);
    settle(&mut d);
    let after=d.dock.layers.touch.offset;
    assert!(after<bottom-140.&&!active_visible(&d));
    settle(&mut d);
    assert!((d.dock.layers.touch.offset-after).abs()<1.);
    let menu=trigger(&d);
    tap(&mut d,menu);
    assert!(d.sketch_names_visible()&&active_visible(&d));
    d.activate_panel_layer(d.editor.doc().layers.last().unwrap().id,true);
    settle(&mut d);
    assert!(d.dock.layers.touch.offset<1.);
}

#[test]
fn a_transient_narrow_screen_collapses_only_the_name_column_and_keeps_the_toolbar_clear(){
    let mut d=desk();
    d.sketch_strip_example(true);
    for left in [false,true] {
        d.controls.left_handed=left;
        for (w,h) in [(1280,800),(580,790),(465,800),(384,820),(760,428)] {
            d.size=[w*2,h*2];
            settle(&mut d);
            let screen=d.context.screen_rect();
            let rail=d.sketch_strip_bounds(screen);
            assert!(screen.contains_rect(rail)&&screen.contains_rect(bounds(&d)));
            assert!(!d.shell.hot.unwrap().toolbar.intersects(rail));
            assert!(!bounds(&d).intersects(rail));
            assert_eq!(d.sketch_names_visible(),w>=465);
            assert_eq!(rail.width()>=180.,w>=465);
            if w>=465 {
                for label in ["新建调整图层","图层独立编辑","建立图层组","完整图层面板"]{
                    let ctrl=header(&d,label);
                    assert!(rail.contains_rect(ctrl)&&ctrl.width()>34.);
                }
            }
        }
    }
}
