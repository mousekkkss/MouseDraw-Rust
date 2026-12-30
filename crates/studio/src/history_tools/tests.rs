use super::*;
use canvas::{Editor,Depth,Layer};
use std::{path::PathBuf,time::Instant};
fn scene()->Document{
    let mut d=Document::new(141,9,Depth::Sixteen).unwrap();
    d.paper=None;
    d.active_mut().pixels.row_mut(130,4,141)[0]=[451,789,801,31642];
    d
}
fn desk()->Desk{
    let mut d=Desk::new(PathBuf::new(),false,None);
    d.editor=Editor::new(scene());
    d.tick_history_tools();
    d
}
fn action(d:&mut Desk,a:Action){
    let mut h=std::mem::take(&mut d.history_tools);
    h.action(d,a).unwrap();
    d.history_tools=h;
    let start=Instant::now();
    while d.history_tools.busy(){
        d.tick_history_tools();
        assert!(d.history_tools.problem.is_none(),"{:?}",d.history_tools.problem);
        assert!(start.elapsed()<Duration::from_secs(15));
        std::thread::sleep(Duration::from_millis(2));
    }
}
#[test]
fn full_merged_and_layer_snapshots_are_distinct_and_restore_is_undoable(){
    let ctx=Work::standalone();
    let mut d=desk();
    let mut row=Layer::empty(2,"纹理");
    row.pixels.row_mut(130,4,141)[0]=[65033,31,52,46198];
    d.editor.edit("添加",|doc|{doc.layers.push(row);doc.active=2;Ok(())}).unwrap();
    let point=d.editor.revision();
    for kind in [Kind::Full,Kind::Merged,Kind::Layer]{
        action(&mut d,Action::Use(Origin::Revision(point),Read::Capture("capture".into(),kind)));
    }
    let book=d.history_tools.book();
    assert_eq!(book.items.len(),3);
    let data=|i:usize|book.items[i].body.clone().read(64*MIB,&ctx).unwrap();
    let (full,merged,single)=(data(0),data(1),data(2));
    assert_eq!(full.layers.len(),2);
    assert_eq!(merged.layers.len(),1);
    assert_eq!(merged.current_plane().pixel(130,4),canvas::sample(&full,130,4,false));
    assert_eq!(single.current_plane().pixel(130,4),[65033,31,52,46198]);
    d.editor.edit("删除",|doc|{doc.layers.pop();doc.active=1;Ok(())}).unwrap();
    action(&mut d,Action::Use(Origin::Snapshot(3),Read::Restore));
    assert_eq!(d.editor.doc().active,2);
    assert!(d.editor.undo());
    assert_eq!(d.editor.doc().layers.len(),1);
    action(&mut d,Action::Use(Origin::Snapshot(1),Read::Restore));
    assert_eq!(d.editor.doc().layers.len(),2);
    assert!(d.editor.undo());
    assert_eq!(d.editor.doc().layers.len(),1);
}

#[test]
fn repeated_history_pages_fit_both_live_and_packed_paths_and_charge_only_cold_origins(){
    let ctx=Work::standalone();
    let mut d=Document::new(16_384,256,Depth::Sixteen).unwrap();
    d.paper=None;
    let pixels=&mut d.active_mut().pixels;
    let hidden=[101,5001,257,0];
    pixels.row_mut(0,0,16_384)[0]=hidden;
    let tile=pixels.tile([0,0]).unwrap().clone();
    for n in 1..256{pixels.set([n%128,n/128],Some(tile.clone()));}
    let cap=16*MIB;
    let live=catalog::capture(d.clone(),"shared".into(),Kind::Full,8*MIB,cap,&ctx).unwrap();
    assert!(matches!(&live.body,catalog::Body::Shared(_)));
    let (doc,free)=live.body.for_capture(cap,&ctx).unwrap();
    assert_eq!(free,cap);
    assert!(catalog::source(&doc,true,"source".into(),Origin::Revision(9),doc.dimensions(),MIB,&ctx).is_ok());
    let small=catalog::capture(d.clone(),"packed".into(),Kind::Full,64<<10,cap,&ctx).unwrap();
    assert!(matches!(&small.body,catalog::Body::Packed(_)));
    assert!(small.bytes<=64<<10);
    let (restored,free)=small.body.for_capture(cap,&ctx).unwrap();
    assert_eq!(free+mds::document_charge(&restored,cap,&ctx).unwrap(),cap);
    assert_eq!(restored.active_layer().pixels.pixel(127*128,128),hidden);
    assert!(catalog::capture(d,"too small".into(),Kind::Full,64<<10,2*MIB,&ctx).is_err());
}
#[test]
fn selecting_a_frozen_revision_as_a_paint_source_does_not_move_the_cursor(){
    let dir=tempfile::tempdir().unwrap();
    let mut d=desk();
    d.editor.add_layer().unwrap();
    d.editor.add_layer().unwrap();
    let (id,doc)=d.editor.cold_candidate(1).unwrap();
    let spool=mousedraw_workset::Spool::new(dir.path(),16<<20).unwrap();
    let frozen=spool.freeze(&doc,&Work::standalone()).unwrap();
    d.resources.cold.accept(&mut d.editor,id,frozen);
    let p=Origin::Revision(0);
    action(&mut d,Action::Use(p,Read::Select(true)));
    assert_eq!(d.editor.revision(),2);
    assert!(d.editor.history_point(0).unwrap().parked);
    d.history_command(385);
    assert_eq!(d.input.extra,Some(385));
    action(&mut d,Action::Fill(false));
    assert_eq!(d.editor.doc().current_plane().pixel(130,4),[451,789,801,31642]);
    action(&mut d,Action::Jump(0));
    assert_eq!(d.editor.revision(),0);
    assert!(d.editor.can_redo());
    action(&mut d,Action::Clear(true));
    assert!(d.history_tools.book().source.is_none());
    assert_eq!(d.editor.history_len(),1);
}
#[test]
fn manual_save_capture_and_source_removal_never_change_project_pixels(){
    let mut d=desk();
    d.history_tools.prefs.manual=true;
    d.history_on_save();
    let start=Instant::now();
    while !d.history_tools.automatic.is_empty(){
        d.tick_history_tools();
        assert!(start.elapsed()<Duration::from_secs(15));
        std::thread::sleep(Duration::from_millis(2));
    }
    let id=d.history_tools.book().items[0].id;
    action(&mut d,Action::Use(Origin::Snapshot(id),Read::Select(false)));
    action(&mut d,Action::Title(id,"改名".into()));
    assert_eq!(d.history_tools.book().source.as_ref().unwrap().title,"改名");
    action(&mut d,Action::Forget(id));
    assert!(d.history_tools.book().source.is_none());
    assert_eq!(d.editor.revision(),0);
    let packed=mds::encode_embedded(d.editor.doc(),8*MIB,&Work::standalone()).unwrap();
    let copy=mds::decode_with_limit(&packed,32*MIB,&Work::standalone()).unwrap();
    assert!(copy.metadata.is_empty()&&copy.assets.is_empty());
}
#[test]
fn panel_and_options_render_across_small_and_large_displays(){
    for docked in [false,true]{
    let mut d=desk();
    d.shell.options.overlay=!docked;
    d.history_open=true;
    assert_eq!(d.side_docked(),docked);
    let ctx=d.context.clone();
    for wh in [vec2(360.,685.),vec2(1280.,845.)]{
        for command in [0u16,380,382,384]{
            if command>0{d.history_command(command);}
            let output=ctx.run(egui::RawInput{
                screen_rect:Some(Rect::from_min_size(Pos2::ZERO,wh)),..Default::default()
            },|ctx|{
                if docked && command==0{d.dock_windows(ctx,d.shell.active_layout);}
                d.history_ui(ctx);
            });
            assert!(!output.shapes.is_empty(),"docked={docked} screen={wh:?} command={command}");
            if command>0{assert!(d.history_back());}
        }
    }
    assert!(!d.history_tools.modal());
    assert!(!d.editor.unsaved());
    }
}
