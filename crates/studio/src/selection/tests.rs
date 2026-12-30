use super::*;
use mousedraw_canvas::Editor;
fn tablet()->Desk{
    let mut d=desk();
    d.gallery.open=false;
    d.shell.options.creative=true;
    d.shell.active_layout=crate::shell::Mode::Tablet;
    d
}
#[test]
fn tablet_oval_refit_subtracts_once_from_original_base_and_keeps_live_handles(){
    let mut d=tablet();
    d.creative_selection_tool(6);
    d.creative_operation(176);
    d.selections.options.mode=Mode::Subtract;
    for (i,(a,b)) in [((83.,65.),(113.,65.)),((113.,65.),(97.,65.))].into_iter().enumerate(){
        let t=i as u64*50000;
        assert!(gesture(&mut d,Device::Pen,7,Phase::Down,a.0,a.1,t));
        assert!(gesture(&mut d,Device::Pen,7,Phase::Up,b.0,b.1,t+20000));
        wait(&mut d);
        let m=d.current_mask().unwrap();
        assert_eq!(m.value(84,65),0);
        assert_eq!(m.value(108,65),if i==0{0}else{65535});
    }
    assert!(d.selection_history(false));
    assert_eq!(d.current_mask().unwrap().value(108,65),0);
    assert!(d.selection_history(true));
    assert_eq!(d.current_mask().unwrap().value(108,65),65535);
    assert!(d.creative_selection_close(false));
    assert!(d.editor.doc().selection.is_none());
}
#[test]
fn tablet_closed_curve_and_straight_polygon_have_distinct_coverage(){
    for curved in [false,true]{
        let mut d=tablet();
        d.creative_selection_tool(if curved{5}else{4});
        for (n,(x,y)) in [(43.,44.),(133.,44.),(135.,106.),(43.,106.)].into_iter().enumerate(){
            let t=500000*(n+1)as u64;
            assert!(gesture(&mut d,Device::Pen,7,Phase::Down,x,y,t));
            assert!(gesture(&mut d,Device::Pen,7,Phase::Up,x,y,t+10000));
        }
        if curved{
            assert!(gesture(&mut d,Device::Pen,7,Phase::Down,88.,44.,2600000));
            assert!(gesture(&mut d,Device::Pen,7,Phase::Up,88.,23.,2610000));
        }
        assert!(d.creative_drawing()&&!d.selections.busy());
        assert!(d.selection_enter());wait(&mut d);
        let m=d.editor.doc().selection.as_ref().unwrap();
        assert_eq!(m.value(88,60),65535);
        assert_eq!(m.value(88,30),if curved{65535}else{0});
    }
}
#[test]
fn queued_tablet_additions_and_brush_preferences_are_private(){
    let mut d=tablet();
    let before=d.selections.options.clone();
    d.creative_selection_tool(1);
    for x in [14.,132.]{
        assert!(gesture(&mut d,Device::Pen,3,Phase::Down,x,30.,1100));
        assert!(gesture(&mut d,Device::Pen,3,Phase::Up,x+28.,64.,11100));
    }
    wait(&mut d);
    let m=d.current_mask().unwrap();
    assert_eq!(m.value(30,44),65535);
    assert_eq!(m.value(150,44),65535);
    d.creative_selection_tool(3);
    d.creative_selection_set_pen(56.,0.26,true);
    assert_eq!(d.creative_selection_pen(),Some((56.,0.26,true)));
    assert!(d.creative_selection_close(false));
    assert_eq!(d.selections.options,before);
}
#[test]
fn tablet_selection_keeps_a_private_mask_and_applies_one_transaction(){
    let mut d=tablet();
    let revision=d.editor.revision();
    d.creative_selection_tool(1);
    assert!(d.creative_selecting());
    assert!(gesture(&mut d,Device::Pen,2,Phase::Down,28.,22.,7000));
    assert!(gesture(&mut d,Device::Pen,2,Phase::Up,120.,87.,27000));
    wait(&mut d);
    assert_eq!(d.current_mask().unwrap().bounds(),Some([28,22,120,87]));
    assert!(d.editor.doc().selection.is_none());
    d.creative_operation(179);wait(&mut d);
    assert_eq!(d.current_mask().unwrap().value(70,42),0);
    assert!(d.selection_history(false));
    assert_eq!(d.current_mask().unwrap().value(70,42),65535);
    d.creative_selection_tool(3);
    d.selections.options.mode=Mode::Subtract;
    pen(&mut d);wait(&mut d);
    assert!(d.current_mask().unwrap().value(114,84)<65535);
    assert_eq!(d.editor.revision(),revision);
    assert!(d.creative_selection_close(true));
    assert!(d.editor.doc().selection.is_some());
    assert!(d.editor.undo());
    assert!(d.editor.doc().selection.is_none()&&!d.editor.undo());
}
#[test]
fn tablet_mask_cancel_restores_sampling_tool_and_never_replaces_external_changes(){
    let mut d=tablet();
    d.input.picker=true;
    d.creative_selection_tool(7);
    assert!(!d.selections.options.contiguous&&!d.input.picker);
    d.creative_operation(176);
    assert!(d.current_mask().is_some());
    d.editor.edit("external",|doc|{doc.selection=Some(Selection::new(doc.dimensions(),128));Ok(())}).unwrap();
    assert!(!d.creative_selection_close(true));
    assert!(d.creative_selection_close(false));
    assert!(d.input.picker&&d.selections.options.contiguous);
    assert_eq!(d.editor.doc().selection.as_ref().unwrap().value(2,2),128);
}
#[test]
fn tablet_completion_waits_for_pending_brush_selection(){
    let mut d=tablet();
    d.creative_selection_tool(3);
    pen(&mut d);
    assert!(d.selection_enter());
    wait(&mut d);
    assert!(!d.creative_selecting());
    assert!(d.editor.doc().selection.as_ref().unwrap().value(124,87)>0);
    assert!(d.editor.doc().active_layer().pixels.is_empty());
}
fn desk()->Desk{
    let mut d=Desk::new(Default::default(),false,None);
    d.size=[800,580];
    d.editor=Editor::new(Document::new(258,146,Depth::Sixteen).unwrap());
    d.view=View::new([258,146]);
    d.view.layout(Rect::from_min_size(Pos2::ZERO,vec2(800.,580.)));
    d.view.zoom=2.;d.view.fitted=false;
    d.tick_selection();
    d
}
fn wait(d:&mut Desk){
    let start=std::time::Instant::now();
    while d.selections.busy(){
        d.tick_selection();
        assert!(start.elapsed()<Duration::from_secs(10),"{}",d.message);
        std::thread::sleep(Duration::from_millis(1));
    }
}
fn gesture(d:&mut Desk,source:Device,id:u64,phase:Phase,x:f32,y:f32,t:u64)->bool{
    let pos=d.view.screen(pos2(x,y));
    let p=Pointer{source,phase,id,x:pos.x,y:pos.y,time_us:t,buttons:1,pressure:0.92,tilt_x:0.15,tilt_y:0.17,azimuth:0.8};
    d.selection_pointer(p,pos)
}
fn pen(d:&mut Desk){
    assert!(gesture(d,Device::Pen,1,Phase::Down,112.,87.,10000));
    assert!(gesture(d,Device::Pen,1,Phase::Move,126.,87.,19000));
    assert!(gesture(d,Device::Pen,1,Phase::Up,143.,87.,26000));
}
#[test]
fn selection_commands_exclude_layer_path_and_unknown_entries(){
    for id in [184,185,186,187,188,189,334,337]{assert!(Desk::selection_supports(id));}
    for code in [171,175,192,201,202,203,204,205,206,207,208,271,272,273,300,301,302,328,331,332,333,335,336,338,354,360,372]{
        assert!(Desk::selection_supports(code));
    }
    for code in [131,170,176,183,190,191,209,270,274,303,339,353,373,415,416]{assert!(!Desk::selection_supports(code));}
    assert_eq!(pointer::operation(Mode::Replace,271,true,true,true),Mode::Intersect);
    assert_eq!(pointer::operation(Mode::Replace,335,true,false,false),Mode::Add);
    assert_eq!(pointer::operation(Mode::Add,336,true,true,false),Mode::Subtract);
}

#[test]
fn selection_workspace_is_modal_in_landscape_and_portrait_and_cancels_without_edits(){
    let mut d=desk();
    for (code,size) in [(184,[1160,680]),(186,[430,815]),(188,[512,371]),(189,[391,813])]{
        d.size=size;
        let revision=d.editor.revision();
        assert!(d.selection_command(code));
        assert!(d.selections.modal());
        for i in 1..=2{let _=d.run(Duration::from_millis(i*16+u64::from(code)*100));}
        assert!(d.selection_cancel());
        assert_eq!(d.editor.revision(),revision);
        assert!(!d.selections.modal());
    }
}
#[test]
fn quick_mask_returns_to_a_non_brush_tool_without_resetting_the_foreground(){
    let mut d=desk();
    d.input.extra=Some(274);
    d.color=[3,17,221];
    d.selection_command(204);
    assert!(d.input.extra.is_none());
    d.selection_command(204);
    assert_eq!(d.input.extra,Some(274));
    assert_eq!(d.color,[3,17,221]);
}
#[test]
fn mirrored_marquee_and_polygon_node_undo_do_not_touch_paint(){
    let mut d=desk();
    d.view.mirror=true;
    assert!(d.selection_command(271));
    assert!(gesture(&mut d,Device::Pen,2,Phase::Down,117.,20.,3));
    assert!(gesture(&mut d,Device::Pen,2,Phase::Up,148.,97.,9));
    wait(&mut d);
    assert_eq!(d.editor.doc().selection.as_ref().unwrap().bounds(),Some([117,20,148,97]));
    assert!(d.editor.doc().active_layer().pixels.is_empty());
    d.selection_command(331);
    for (i,(x,y)) in [(18.,12.),(84.,12.),(84.,50.),(18.,50.)].into_iter().enumerate(){
        let t=(i as u64+1)*500000;
        assert!(gesture(&mut d,Device::Mouse,5,Phase::Down,x,y,t));
        assert!(gesture(&mut d,Device::Mouse,5,Phase::Up,x,y,t+20));
    }
    assert!(d.selection_history(false));
    assert_eq!(d.selections.path.as_ref().unwrap().points.len(),3);
    assert!(d.selection_enter());
    wait(&mut d);
    assert_eq!(d.editor.doc().selection.as_ref().unwrap().bounds(),Some([18,12,84,50]));
}
#[test]
fn quick_mask_cancellation_and_private_history_restore_the_original_tools(){
    let mut d=desk();
    d.color=[13,24,51];d.background=[55,63,75];
    let original=d.editor.revision();
    d.selection_command(204);
    assert_eq!(d.color,[0;3]);
    assert!(d.selection_finish());
    assert_eq!(d.editor.revision(),original);
    assert!(d.editor.doc().selection.is_none());
    d.selection_command(204);
    pen(&mut d);wait(&mut d);
    let changed=d.current_mask().unwrap().value(126,87);
    assert!(changed<65535,"{}",d.message);
    assert_eq!(d.editor.revision(),original);
    assert!(d.selection_history(false));
    assert_eq!(d.current_mask().unwrap().value(126,87),65535);
    assert!(d.selection_history(true));
    assert_eq!(d.current_mask().unwrap().value(126,87),changed);
    assert!(d.selection_cancel());
    assert_eq!((d.color,d.background),([13,24,51],[55,63,75]));
    assert_eq!(d.editor.revision(),original);
    assert!(d.editor.doc().selection.is_none());
    d.selection_command(204);pen(&mut d);wait(&mut d);
    assert!(d.selection_finish());
    assert!(d.editor.doc().selection.is_some());
    d.editor.undo();
    assert!(d.editor.doc().selection.is_none());
}
#[test]
fn cancelled_pen_and_two_finger_takeover_leave_no_unfinished_selection(){
    let mut d=desk();
    d.selection_command(335);
    assert!(gesture(&mut d,Device::Pen,2,Phase::Down,80.,56.,10));
    assert!(gesture(&mut d,Device::Finger,4,Phase::Down,90.,57.,15));
    assert!(d.selection_captured());
    assert!(gesture(&mut d,Device::Pen,2,Phase::Cancel,112.,57.,23));
    assert!(!d.selection_captured());
    assert!(gesture(&mut d,Device::Finger,8,Phase::Down,70.,56.,100));
    assert!(gesture(&mut d,Device::Finger,9,Phase::Down,90.,57.,110));
    assert!(!d.selection_captured());
    assert!(d.input.gesture.contains(8)&&d.input.gesture.contains(9));
    assert!(!d.selections.busy());
    assert!(d.editor.doc().selection.is_none());
}
#[test]
fn extra_channel_edits_share_one_plane_and_survive_undo(){
    let mut d=desk();
    let original=Selection::rectangle(d.editor.doc().dimensions(),[41,41],[95,95]);
    d.commit_mask("合成选区",Some(original.clone())).unwrap();
    d.selection_command(172);wait(&mut d);
    assert!(d.editor.doc().selection.is_none());
    let rows=mask::channels(d.editor.doc()).unwrap();
    assert_eq!(rows.len(),1,"{}",d.message);
    assert!(rows[0].selection_layer);
    let key=rows[0].key();
    assert_eq!(d.editor.doc().planes[&key].pixel(84,84)[3],65535);
    assert!(d.selections.channels.edit.is_some());
    pen(&mut d);wait(&mut d);
    assert!(d.editor.doc().planes[&key].pixel(126,87)[3]>0,"{}",d.message);
    assert!(d.editor.doc().active_layer().pixels.is_empty());
    assert!(d.editor.undo());
    d.tick_selection();
    assert_eq!(d.editor.doc().planes[&key].pixel(126,87)[3],0);
    d.selection_command(173);wait(&mut d);
    assert_eq!(d.current_mask().unwrap().bounds(),original.bounds());
}
#[test]
fn stale_async_result_cannot_revert_a_newer_edit(){
    let mut d=desk();
    d.selection_command(335);pen(&mut d);
    d.editor.edit("先完成的修改",|doc|{doc.active_mut().name="保留这个名称".into();Ok(())}).unwrap();
    wait(&mut d);
    assert!(d.editor.doc().selection.is_none());
    assert_eq!(d.editor.doc().active_layer().name,"保留这个名称");
}
#[test]
fn editing_red_preserves_other_words_alpha_and_selection_gate(){
    let mut d=desk();
    let base=[345,1712,64200,31201];
    d.editor.edit("样本",|doc|{
        let width=doc.width;
        for x in 104..154{doc.active_mut().pixels.row_mut(x,87,width)[0]=base;}
        doc.selection=Some(Selection::rectangle(doc.dimensions(),[120,82],[130,92]));
        Ok(())
    }).unwrap();
    d.color=[255;3];
    d.selection_command(362);pen(&mut d);wait(&mut d);
    let target=&d.editor.doc().active_layer().pixels;
    assert_ne!(target.pixel(126,87)[0],base[0],"{}",d.message);
    assert_eq!(target.pixel(126,87)[1..],base[1..]);
    assert_eq!(target.pixel(137,87),base);
    d.selection_command(361);
    assert!(!d.selections.channels.editing());
}

#[test]
fn group_and_vector_coverage_ignore_unrelated_artwork_and_undo_cleanly(){
    let mut d=desk();
    d.editor.edit("group fixture",|doc|{
        doc.layers.push(Layer::empty(2,"working"));
        doc.active=2;
        doc.layers[0].pixels.row_mut(20,20,258)[0]=[65535;4];
        doc.layers[1].pixels.row_mut(138,97,258)[0]=[100,0,0,29473];
        let mut vector=Selection::new(doc.dimensions(),65535);
        vector.row_mut(117,73)[0]=11601;
        mousedraw_canvas::vector_mask::set(doc,2,Some(&vector))?;
        Ok(())
    }).unwrap();
    let before=mousedraw_delta::digest(d.editor.doc()).unwrap();
    d.load_coverage(Mode::Replace,true);
    wait(&mut d);
    let s=d.editor.doc().selection.as_ref().unwrap();
    assert_eq!(s.value(117,73),11601);
    assert_eq!(s.value(160,45),65535);
    assert!(d.editor.undo());
    assert_eq!(before,mousedraw_delta::digest(d.editor.doc()).unwrap());
    d.editor.group_layers(&[2]).unwrap();
    assert!(d.editor.doc().active_layer().group);
    let group=mousedraw_delta::digest(d.editor.doc()).unwrap();
    assert!(d.run_command(190));
    wait(&mut d);
    let s=d.editor.doc().selection.as_ref().unwrap();
    assert_eq!(s.value(20,20),0);
    assert_eq!(s.value(138,97),29473);
    assert!(d.editor.undo());
    assert_eq!(group,mousedraw_delta::digest(d.editor.doc()).unwrap());
}
