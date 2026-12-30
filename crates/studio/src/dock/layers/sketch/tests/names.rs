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
