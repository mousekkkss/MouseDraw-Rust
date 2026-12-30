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
fn packed_layer_keeps_its_mask_and_uses_the_live_clipping_group(){
    let ctx=Work::standalone();
    let cap=32*MIB;
    let mut d=scene();
    let mut mask=canvas::Tiles::default();
    mask.row_mut(130,4,141)[0]=[0,0,0,53271];
    let l=d.active_mut();
    l.mask=Some(mask);
    l.mask_density=20013;l.mask_default=1307;l.mask_linked=false;
    l.metadata.insert(canvas::effect::OLD_ROW.into(),
        r#"{"warpSelection":2,"filters":[{"mask":4}],"other":{"mask":2}}"#.into());
    let selection=canvas::Selection::new(d.dimensions(),4179);
    canvas::vector_mask::set(&mut d,1,Some(&selection)).unwrap();
    let mut plane=canvas::Tiles::default();
    plane.row_mut(130,4,141)[0]=[49017,19,33,0];
    d.planes.insert("mds1.plane.2".into(),plane.clone());
    d.planes.insert("mds1.plane.4".into(),plane);
    let single=catalog::capture(d.clone(),"single".into(),Kind::Layer,96<<10,cap,&ctx).unwrap();
    assert!(matches!(&single.body,catalog::Body::Packed(_)));
    let (point,free)=single.body.for_capture(cap,&ctx).unwrap();
    assert!(!point.planes["mds1.plane.4"].same(&d.planes["mds1.plane.4"]));
    let mut group=Layer::empty(7,"新组");group.group=true;
    let mut base=Layer::empty(2,"底层");
    base.parent=Some(7);base.link=Some(3);
    base.metadata.insert(canvas::effect::OLD_ROW.into(),r#"{"warpSelection":2}"#.into());
    d.layers.insert(0,base);d.layers.push(group);
    let dest=d.active_mut();
    dest.parent=Some(7);dest.link=Some(3);dest.clip=true;
    dest.mask_density=65535;dest.mask=None;dest.pixels=canvas::Tiles::default();
    d.planes.get_mut("mds1.plane.2").unwrap().row_mut(130,4,141)[0][0]=49019;
    canvas::vector_mask::set(&mut d,1,None).unwrap();
    d.canonicalize().unwrap();
    let out=catalog::restore(point,d.clone(),Kind::Layer,free,&ctx).unwrap();
    let l=out.active_layer();
    assert_eq!((l.id,l.parent,l.link,l.clip),(1,Some(7),Some(3),true));
    assert_eq!(l.mask.as_ref().unwrap().pixel(130,4)[3],53271);
    assert_eq!((l.mask_density,l.mask_default,l.mask_linked),(20013,1307,false));
    assert_eq!(canvas::vector_mask::get(&out,1).unwrap().1,4179);
    assert_eq!(l.pixels.pixel(130,4),[451,789,801,31642]);
    let row:serde_json::Value=serde_json::from_str(&l.metadata[canvas::effect::OLD_ROW]).unwrap();
    assert_eq!(row["filters"][0]["mask"],4);
    let n=row["warpSelection"].as_u64().unwrap();
    assert_ne!(n,2);assert_eq!(row["other"]["mask"],2);
    assert_eq!(out.planes[&format!("mds1.plane.{n}")].pixel(130,4),[49017,19,33,0]);
    assert_eq!(out.planes["mds1.plane.2"].pixel(130,4),[49019,19,33,0]);
    assert!(out.planes["mds1.plane.4"].same(&d.planes["mds1.plane.4"]));
    assert_eq!(out.layer(2).unwrap().metadata,d.layer(2).unwrap().metadata);
    assert!(!out.edit_mask);
}

#[test]
fn compressed_merged_and_layer_snapshots_keep_the_external_proof_and_working_space(){
    use mousedraw_filters::icc::{self,Settings,Profile,Kind as Space};
    let ctx=Work::standalone();
    let mut d=scene();
    let working=Profile::builtin(Space::Adobe);
    let proof=Profile::import(Profile::builtin(Space::P3).bytes().unwrap(),"校样").unwrap();
    let original=Settings{assigned:working,target:proof,intent:3,paper:true,..Default::default()};
    original.apply(&mut d).unwrap();
    let cap=32*MIB;
    for kind in [Kind::Layer,Kind::Merged]{
        let snap=catalog::capture(d.clone(),"color".into(),kind,96<<10,cap,&ctx).unwrap();
        assert!(matches!(&snap.body,catalog::Body::Packed(_)));
        let decoded=snap.body.read(cap,&ctx).unwrap();
        let cfg=Settings::read(&decoded).unwrap();
        assert_eq!(cfg.intent,3);
        assert!(cfg.paper);
        assert_eq!(decoded.assets[icc::ASSIGNED],d.assets[icc::ASSIGNED]);
        assert_eq!(decoded.assets[icc::TARGET],d.assets[icc::TARGET]);
        let mut changed=d.clone();
        let later=Settings{assigned:Profile::builtin(Space::Srgb),..Default::default()};
        later.apply(&mut changed).unwrap();
        let after=catalog::restore(decoded,changed.clone(),kind,cap,&ctx).unwrap();
        if kind==Kind::Layer{
            assert_eq!(after.assets[icc::ASSIGNED],changed.assets[icc::ASSIGNED]);
            assert!(!after.assets.contains_key(icc::TARGET));
        }else{
            assert_eq!(after.assets[icc::TARGET],d.assets[icc::TARGET]);
        }
    }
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
