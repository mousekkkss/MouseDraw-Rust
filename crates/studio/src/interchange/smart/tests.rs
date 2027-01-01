use super::*;
use mousedraw_canvas::Editor;
pub(super) mod admission;

const CAP:usize=64<<20;
fn scene(red:u16)->Document{
    let mut doc=Document::new(18,13,Depth::Sixteen).unwrap();
    doc.paper=None;
    doc.active_mut().pixels.row_mut(2,1,18)[0]=[red,5432,1,65535];
    doc
}
fn desk(root:PathBuf)->(Desk,u64){
    let mut d=Desk::new(root,false,None);
    d.gallery.open=false;
    let ctx=Work::standalone();
    let mut host=scene(5);
    let input=smart::Source::from_document(scene(901),"Study",CAP,&ctx).unwrap();
    let id=smart::place(&mut host,input,smart::Fit::Actual,false,CAP,&ctx).unwrap();
    d.editor=Editor::new(host);
    d.projects.delay_ms=3500;
    (d,id)
}
fn ink(d:&mut Desk,red:u16){
    d.editor.edit("合成笔画",|doc|{
        doc.active_mut().pixels.row_mut(2,1,18)[0]=[red,5432,1,65535];
        Ok(())
    }).unwrap();
}
fn red(doc:&Document)->u16{doc.active_layer().pixels.pixel(2,1)[0]}
fn until(d:&mut Desk,ready:impl Fn(&Desk)->bool){
    let start=Instant::now();
    loop{
        d.tick_interchange();
        d.tick_projects();
        assert_eq!(d.interchange.problem,None);
        if ready(d){return;}
        assert!(start.elapsed()<Duration::from_secs(20),"{} {:?}",d.message,d.projects.current.io.warning());
        std::thread::sleep(Duration::from_millis(4));
    }
}
#[test]
fn nested_edits_only_clean_after_the_containing_file_is_saved(){
    let root=tempfile::tempdir().unwrap();
    let (mut d,id)=desk(root.path().to_owned());
    let main=d.projects.current.key;
    d.delivery("smartEdit");
    until(&mut d,|d|d.interchange.smart_child(d.projects.current.key));
    let child=d.projects.current.key;
    assert_ne!(child,main);
    assert!(d.interchange.smart_tab(main));
    assert!(d.projects.current.io.embedded);
    assert!(d.projects.current.path.is_none());
    assert_eq!(red(d.editor.doc()),901);
    ink(&mut d,2307);
    let log=d.projects.current.io.log_path.clone();
    until(&mut d,|d|!d.projects.current.io.busy()&&log.exists());
    assert_eq!(red(&mousedraw_mds::load(&log,&Work::standalone()).unwrap().0),2307);
    assert!(d.editor.unsaved());
    assert!(d.smart_save());
    until(&mut d,|d|!d.interchange.busy()&&!d.editor.unsaved()&&!d.projects.current.io.busy()&&!log.exists());
    let path=d.projects.tabs.iter().find(|t|t.file.key==main).unwrap().file.path.clone().unwrap();
    let saved=mousedraw_mds::load(&path,&Work::standalone()).unwrap().0;
    assert_eq!(red(&saved),2307);
    assert_eq!(red(&smart::source(&saved,id,CAP,&Work::standalone()).unwrap().doc),2307);
    assert!(d.projects.current.path.is_none());
    ink(&mut d,4911);
    assert!(d.smart_back());
    until(&mut d,|d|!d.interchange.busy()&&d.projects.current.key==main);
    assert_eq!(red(d.editor.doc()),4911);
    assert!(!d.interchange.smart_tab(main));
    assert!(!d.interchange.smart_child(child));
    assert_eq!(d.editor.history().count(),1);
    assert!(d.editor.undo());
    assert_eq!(red(d.editor.doc()),901);
    assert_eq!(std::fs::read_dir(path.parent().unwrap()).unwrap().flatten()
        .filter(|f|f.path().extension().is_some_and(|x|x=="mds")).count(),1);
}
#[test]
fn a_stroke_during_application_exit_keeps_the_child_and_gets_its_own_recovery_log(){
    let root=tempfile::tempdir().unwrap();
    let (mut d,_)=desk(root.path().to_owned());
    let parent=d.projects.current.key;
    d.delivery("smartEdit");
    until(&mut d,|d|d.interchange.smart_child(d.projects.current.key));
    let child=d.projects.current.key;
    let log=d.projects.current.io.log_path.clone();
    d.prompt_close(true);
    d.tick_tabs();
    assert!(d.interchange.busy());
    // Simulate a completed edit arriving between a close request and the
    // following journal tick. The parent has not been modified yet.
    ink(&mut d,9273);
    d.tick_projects();
    assert!(d.editor.committed_unsaved());
    let mut state=std::mem::take(&mut d.interchange);
    assert!(state.smart.sessions.tick(&mut d,false).is_err());
    d.interchange=state;
    assert_eq!(d.projects.current.key,child);
    d.tick_tabs();
    assert!(!d.requests.iter().any(|r|matches!(r,Request::Exit)));
    assert_eq!(red(d.project_editor(parent).unwrap().doc()),901);
    until(&mut d,|d|!d.projects.current.io.busy()&&log.exists());
    assert_eq!(red(&mousedraw_mds::load(&log,&Work::standalone()).unwrap().0),9273);
    assert!(d.editor.committed_unsaved());
    assert!(d.smart_back());
    until(&mut d,|d|!d.interchange.busy()&&d.projects.current.key==parent);
    assert_eq!(red(d.editor.doc()),9273);
    assert!(!log.exists());
}

#[test]
fn opening_or_returning_from_a_child_never_discards_a_late_text_draft(){
    let root=tempfile::tempdir().unwrap();
    let (mut d,id)=desk(root.path().to_owned());
    let parent=d.projects.current.key;
    let mut state=std::mem::take(&mut d.interchange);
    let sessions=&mut state.smart.sessions;
    d.typography_example();
    assert!(d.typography.modal());
    assert!(sessions.open(&mut d,id,"Child".into(),scene(901)).is_err());
    assert_eq!(d.projects.current.key,parent);
    assert!(d.typography.modal());
    assert!(d.typography_back());
    if d.typography.modal(){assert!(d.typography_back());}
    assert!(!d.typography.modal());
    sessions.open(&mut d,id,"Child".into(),scene(901)).unwrap();
    let child=d.projects.current.key;
    let revision=d.editor.revision();
    sessions.request(&mut d,Intent::Return).unwrap();
    assert!(sessions.active());
    // An uncommitted form has no revision and no pending save task.
    d.typography_example();
    assert_eq!(revision,d.editor.revision());
    assert!(d.typography.modal());
    assert!(sessions.tick(&mut d,false).is_err());
    assert!(!sessions.active());
    assert_eq!(d.projects.current.key,child);
    assert!(sessions.child(child));
    assert!(d.typography.modal());
    assert!(sessions.request(&mut d,Intent::Discard).is_err());
    assert_eq!(red(d.project_editor(parent).unwrap().doc()),901);
    d.interchange=state;
}

#[test]
fn switching_away_during_discard_preserves_the_child_and_the_last_applied_parent(){
    let root=tempfile::tempdir().unwrap();
    let (mut d,_)=desk(root.path().to_owned());
    let parent=d.projects.current.key;
    d.delivery("smartEdit");
    until(&mut d,|d|d.interchange.smart_child(d.projects.current.key));
    let child=d.projects.current.key;
    let log=d.projects.current.io.log_path.clone();
    ink(&mut d,701);
    assert!(d.smart_save());
    until(&mut d,|d|!d.interchange.busy()&&!d.editor.unsaved()&&!d.projects.current.io.busy());
    ink(&mut d,22777);
    until(&mut d,|d|!d.projects.current.io.busy()&&log.exists());
    let mut state=std::mem::take(&mut d.interchange);
    state.smart.sessions.request(&mut d,Intent::Discard).unwrap();
    d.interchange=state;
    assert_eq!(red(d.project_editor(parent).unwrap().doc()),701);
    d.tick_projects();
    d.choose_tab(parent);
    let mut state=std::mem::take(&mut d.interchange);
    assert!(state.smart.sessions.tick(&mut d,false).is_err());
    d.interchange=state;
    until(&mut d,|d|d.projects.current.key==parent);
    assert_eq!(red(d.editor.doc()),701);
    assert!(d.project_editor(child).unwrap().committed_unsaved());
    d.choose_tab(child);
    until(&mut d,|d|d.projects.current.key==child&&!d.projects.current.io.busy()&&log.exists());
    assert_eq!(red(&mousedraw_mds::load(&log,&Work::standalone()).unwrap().0),22777);
    ink(&mut d,55441);
    until(&mut d,|d|!d.projects.current.io.busy());
    assert_eq!(red(&mousedraw_mds::load(&log,&Work::standalone()).unwrap().0),55441);
    assert!(d.editor.unsaved());
}

#[test]
fn refusing_to_close_an_ancestor_never_rolls_back_its_applied_contents(){
    let (mut d,_)=desk(PathBuf::new());
    let parent=d.projects.current.key;
    d.delivery("smartEdit");
    until(&mut d,|d|d.interchange.smart_child(d.projects.current.key));
    let child=d.projects.current.key;
    ink(&mut d,4211);
    assert!(d.smart_save());
    until(&mut d,|d|!d.interchange.busy()&&!d.editor.unsaved());
    let mut state=std::mem::take(&mut d.interchange);
    state.smart.sessions.open(&mut d,1,"nested".into(),scene(221)).unwrap();
    d.interchange=state;
    let grandchild=d.projects.current.key;
    d.choose_tab(child);
    until(&mut d,|d|d.projects.current.key==child);
    let mut state=std::mem::take(&mut d.interchange);
    let message=state.smart.sessions.request(&mut d,Intent::Discard).unwrap_err();
    d.interchange=state;
    assert!(message.contains("更深"));
    assert_eq!(red(d.project_editor(parent).unwrap().doc()),4211);
    assert_eq!(red(d.project_editor(grandchild).unwrap().doc()),221);
}

#[test]
fn a_changed_parent_cannot_be_overwritten_by_the_child_or_by_a_late_job(){
    let (mut d,_)=desk(PathBuf::new());
    let parent=d.projects.current.key;
    d.delivery("smartEdit");
    until(&mut d,|d|d.interchange.smart_child(d.projects.current.key));
    ink(&mut d,65213);
    assert!(d.smart_save());
    d.project_editor(parent).unwrap().add_layer().unwrap();
    let after=d.project_editor(parent).unwrap().revision();
    let start=Instant::now();
    while d.interchange.busy(){
        d.tick_interchange();
        assert!(start.elapsed()<Duration::from_secs(15));
        std::thread::sleep(Duration::from_millis(3));
    }
    assert!(d.interchange.problem.as_deref().unwrap().contains("上一级"));
    assert_eq!(d.project_editor(parent).unwrap().revision(),after);
    assert_eq!(red(d.editor.doc()),65213);
    assert!(d.editor.unsaved());
}
#[test]
fn discard_after_idle_update_restores_the_parent(){
    let (mut d,_)=desk(PathBuf::new());
    let parent=d.projects.current.key;
    d.delivery("smartEdit");
    until(&mut d,|d|d.interchange.smart_child(d.projects.current.key));
    ink(&mut d,501);
    d.tick_interchange();d.now+=5.;
    until(&mut d,|d|!d.interchange.busy()&&!d.editor.unsaved());
    assert_eq!(red(d.project_editor(parent).unwrap().doc()),501);
    let mut state=std::mem::take(&mut d.interchange);
    state.smart.sessions.request(&mut d,Intent::Discard).unwrap();
    d.interchange=state;
    until(&mut d,|d|d.projects.current.key==parent);
    assert_eq!(red(d.editor.doc()),901);
}
#[test]
fn old_picker_never_grants_access_and_cancel_keeps_the_original(){
    let (mut d,_)=desk(PathBuf::new());
    d.delivery("placeLinked");
    assert!(matches!(d.requests.pop(),Some(Request::Open)));
    d.editor.add_layer().unwrap();
    assert!(d.interchange_open(Some(PathBuf::from("untouched.png"))));
    assert_eq!(d.interchange.problem.as_deref(),Some(CHANGED));
    assert!(d.interchange_back());
    d.delivery("placeEmbedded");
    assert!(d.interchange_open(None));
    assert!(!d.interchange.modal()&&d.interchange.smart.grants.is_empty());
}
#[test]
fn a_link_update_needs_a_fresh_grant_and_original_exports_never_overwrite(){
    let dir=tempfile::tempdir().unwrap();
    let destination=dir.path().join("item.png");
    publish(&destination,&[9,5],&Work::standalone()).unwrap();
    assert!(publish(&destination,&[0],&Work::standalone()).is_err());
    assert_eq!(std::fs::read(&destination).unwrap(),[9,5]);
    assert!(file(Path::new("relative.png")).is_err());
    let (mut d,_)=desk(PathBuf::new());
    d.editor.edit("模拟重新打开的链接对象",|doc|{
        let layer=doc.active_mut();
        let key=mousedraw_canvas::effect::SMART;
        let mut item:smart::Object=serde_json::from_str(&layer.metadata[key]).unwrap();
        item.linked=true;
        layer.metadata.insert(key.into(),serde_json::to_string(&item).unwrap().into());
        Ok(())
    }).unwrap();
    d.delivery("smartUpdate");
    assert!(matches!(&d.interchange.smart.prompt,Some(Prompt{dialog:Dialog::Update(None),..})));
    assert!(d.interchange_back());
    assert!(!d.interchange.busy());
}

fn approve_copy(d:&mut Desk)->String{
    let mut state=std::mem::take(&mut d.interchange);
    let Some(Prompt{target,dialog:Dialog::Confirm(content)})=state.smart.prompt.take()else{panic!("expected source confirmation");};
    assert!(target.matches(d));
    let name=content.name.clone();
    state.smart.confirm(d,content);
    d.interchange=state;
    assert!(matches!(d.requests.pop(),Some(Request::SaveAs{name:n})if n==name));
    name
}

#[test]
fn original_picker_after_editing_a_placed_jpeg_returns_the_unchanged_file(){
    let dir=tempfile::tempdir().unwrap();
    let (mut d,_)=desk(dir.path().to_owned());
    let mut out=std::io::Cursor::new(Vec::new());
    let settings=output::Settings{format:output::Format::Jpeg,depth:Some(Depth::Eight),..Default::default()};
    let ctx=Work::standalone();
    output::write(&mut out,&scene(1522),&settings,CAP,&ctx).unwrap();
    let data:Arc<[u8]>=out.into_inner().into();
    let item=smart::Source::from_bytes(data.clone(),"Sketch",CAP,&ctx).unwrap();
    let mut doc=scene(91);
    smart::place(&mut doc,item,smart::Fit::Actual,false,CAP,&ctx).unwrap();
    d.editor=Editor::new(doc);
    let parent=d.projects.current.key;
    d.delivery("smartEdit");
    until(&mut d,|d|d.interchange.smart_child(d.projects.current.key));
    assert!(d.has_embedded_source());
    d.editor.edit("添加画笔",|doc|{
        doc.active_mut().pixels.row_mut(2,1,18)[0]=[65535,257,514,65535];
        Ok(())
    }).unwrap();
    assert!(d.smart_back());
    until(&mut d,|d|d.projects.current.key==parent&&!d.interchange.busy());
    d.delivery("smartEdit");
    until(&mut d,|d|d.interchange.smart_child(d.projects.current.key));
    assert_eq!(red(d.editor.doc()),65535);
    assert!(d.has_embedded_source());
    d.delivery("sourceOriginal");
    until(&mut d,|d|d.interchange.smart.prompt.is_some());
    assert!(!d.requests.iter().any(|r|matches!(r,Request::SaveAs{..})));
    let filename=approve_copy(&mut d);
    assert!(filename.ends_with(".jpg"));
    let dest=dir.path().join(filename);
    assert!(d.interchange_save(Some(dest.clone())));
    until(&mut d,|d|!d.interchange.busy());
    assert_eq!(std::fs::read(dest).unwrap().as_slice(),data.as_ref());
}

#[test]
fn recovery_requires_confirmation_before_picking_and_never_changes_the_canvas(){
    let dir=tempfile::tempdir().unwrap();
    let (mut d,_)=desk(PathBuf::new());
    let data=crate::camera_fixture::dng(1);
    let doc=mousedraw_interchange::from_bytes(&data,96*MIB,&Work::standalone()).unwrap().doc;
    d.editor=Editor::new(doc);
    let revision=d.editor.revision();
    assert!(d.has_embedded_source());
    d.delivery("sourceOriginal");
    until(&mut d,|d|d.interchange.smart.prompt.is_some());
    assert!(!d.requests.iter().any(|r|matches!(r,Request::SaveAs{..})));
    assert!(d.interchange_back());
    assert!(!d.interchange.modal());
    d.delivery("sourceOriginal");
    until(&mut d,|d|d.interchange.smart.prompt.is_some());
    let filename=approve_copy(&mut d);
    assert!(filename.ends_with(".dng"));
    let dest=dir.path().join(filename);
    assert!(d.interchange_save(Some(dest.clone())));
    until(&mut d,|d|!d.interchange.busy());
    assert_eq!(std::fs::read(dest).unwrap(),data);
    assert_eq!(d.editor.revision(),revision);
    assert!(!d.requests.iter().any(|r|matches!(r,Request::Share(_))));
}

#[test]
fn embedded_content_picker_rejects_suffix_changes_and_stale_documents(){
    let dir=tempfile::tempdir().unwrap();
    let (mut d,_)=desk(PathBuf::new());
    for stale in [false,true]{
        d.delivery("smartExport");
        until(&mut d,|d|d.interchange.smart.prompt.is_some());
        let filename=approve_copy(&mut d);
        assert!(filename.ends_with(".mds"));
        let dest=dir.path().join(if stale{filename.as_str()}else{"not-project.exe"});
        if stale{d.editor.add_layer().unwrap();}
        assert!(d.interchange_save(Some(dest.clone())));
        assert!(d.interchange.problem.is_some());
        assert!(!dest.exists());
        assert!(d.interchange_back());
    }
}

#[test]
fn legacy_vector_and_paint_masks_match_open_place_and_saved_embedded_content(){
    use mousedraw_canvas::{Selection,vector_mask};
    use mousedraw_paths::{Kind,Mask,Paths,Point,Primitive};
    let dir=tempfile::tempdir().unwrap();
    let path=dir.path().join("masked.mds");
    let ctx=Work::standalone();
    let mut d=scene(29_731);
    d.active_mut().pixels.row_mut(10,5,18)[0]=[615,7033,1709,65535];
    let mut raster=Selection::new(d.dimensions(),65535);
    raster.row_mut(10,5)[0]=33331;
    raster.install_mask(d.active_mut());
    let rectangle=Primitive::new(Kind::Rect,Point::new(6.,0.),Point::new(16.,12.)).build("window").unwrap();
    let mask=Mask::new(Paths::single(rectangle));
    mousedraw_paths::set_mask(&mut d,1,Some(&mask),mousedraw_paths::Work::new(&ctx,CAP)).unwrap();
    mousedraw_legacy::write(&path,&d,&[],&ctx).unwrap();
    let bytes=std::fs::read(&path).unwrap();
    let check=|doc:&Document|{
        let layer=doc.active_layer();
        assert_eq!(layer.pixels.pixel(2,1),[29_731,5432,1,65535]);
        assert!(mousedraw_paths::layer_mask(layer).unwrap().unwrap().enabled);
        assert_eq!(vector_mask::weight(doc,layer,2,1),0);
        assert_eq!(vector_mask::weight(doc,layer,10,5),33331);
        assert_eq!(mousedraw_canvas::sample(doc,2,1,true)[3],0);
    };
    check(&mousedraw_interchange::from_bytes(&bytes,CAP,&ctx).unwrap().doc);
    check(&mousedraw_interchange::open(&path,CAP,&ctx).unwrap().doc);
    let source=smart::Source::open(&path,CAP,&ctx).unwrap();
    check(&source.doc);
    let mut host=scene(0);
    host.active_mut().pixels=Default::default();
    let id=smart::place(&mut host,source,smart::Fit::Actual,false,CAP,&ctx).unwrap();
    assert_eq!(host.active_layer().pixels.pixel(2,1)[3],0);
    assert_eq!(host.active_layer().pixels.pixel(10,5)[3],33331);
    let payload=smart::extract_content(&host,id,CAP,&ctx).unwrap();
    check(&mousedraw_mds::decode_with_limit(&payload.data,CAP,&ctx).unwrap());
    let mut app=Desk::new(PathBuf::new(),false,None);
    app.gallery.open=false;
    app.open_gallery_file(path.clone());
    until(&mut app,|d|d.projects.current.source.as_ref()==Some(&path));
    check(app.editor.doc());
    assert_eq!(std::fs::read(path).unwrap(),bytes);
}

#[test]
fn command_142_still_recovers_each_old_original_after_a_group_id_collision(){
    let dir=tempfile::tempdir().unwrap();
    let (mut d,_)=desk(PathBuf::new());
    let ctx=Work::standalone();
    let mut old=scene(1);
    old.layers.push(Layer::empty(2,"Second"));
    for (slot,l) in old.layers.iter_mut().enumerate(){
        l.metadata.insert(mousedraw_canvas::effect::OLD_ROW.into(),serde_json::json!({
            "smart":{"id":"collision","name":"copy.mds","format":"mds","source":slot+3,
                "attachment":slot,"matrix":[1,0,0,1,0,0]}
        }).to_string().into());
        let bytes=mousedraw_mds::encode_embedded(&scene(7700+slot as u16),CAP,&ctx).unwrap();
        old.assets.insert(format!("mds1.asset.{slot}"),bytes.into());
    }
    assert!(smart::upgrade(&mut old,1,CAP,&ctx).is_err());
    for slot in 0..2{
        old.active=slot+1;
        d.editor=Editor::new(old.clone());
        let revision=d.editor.revision();
        assert!(d.run_command(142));
        until(&mut d,|d|d.interchange.smart.prompt.is_some());
        assert!(!d.requests.iter().any(|r|matches!(r,Request::SaveAs{..})));
        assert!(approve_copy(&mut d).ends_with(".mds"));
        let dest=dir.path().join(format!("recovered-{slot}.mds"));
        assert!(d.interchange_save(Some(dest.clone())));
        until(&mut d,|d|!d.interchange.busy());
        let bytes=std::fs::read(dest).unwrap();
        assert_eq!(bytes.as_slice(),old.assets[&format!("mds1.asset.{slot}")].as_ref());
        assert_eq!(d.editor.revision(),revision);
        assert_eq!(d.editor.doc().active,slot+1);
        assert!(!d.requests.iter().any(|r|matches!(r,Request::Share(_))));
    }
}

#[test]
fn native_crop_copy_survives_reopening_and_does_not_replace_the_live_undo_point(){
    use mousedraw_edits::{Work as Edit,crop};
    let ctx=Work::standalone();
    let dir=tempfile::tempdir().unwrap();
    let mut original=scene(1079);
    original.active_mut().pixels.row_mut(17,12,18)[0]=[113,63,50789,0];
    crop::reframe(&mut original,[8,6],[-1,-1],true,&mut Edit::new(&ctx,CAP)).unwrap();
    let bytes=original.assets[crop::SOURCE].clone();
    let copy=mousedraw_mds::encode_embedded(&original,CAP,&ctx).unwrap();
    let (mut d,_)=desk(PathBuf::new());
    d.editor=Editor::new(mousedraw_mds::decode_with_limit(&copy,CAP,&ctx).unwrap());
    let initial=red(d.editor.doc());
    ink(&mut d,61_201);
    let revision=d.editor.revision();
    assert!(d.has_embedded_source());
    d.delivery("sourceOriginal");
    until(&mut d,|d|d.interchange.smart.prompt.is_some());
    assert!(matches!(&d.interchange.smart.prompt,Some(Prompt{dialog:Dialog::Confirm(item),..})
        if item.kind==smart::PayloadKind::NativeCrop));
    assert!(!d.requests.iter().any(|r|matches!(r,Request::SaveAs{..})));
    let path=dir.path().join(approve_copy(&mut d));
    assert!(d.interchange_save(Some(path.clone())));
    until(&mut d,|d|!d.interchange.busy());
    assert_eq!(std::fs::read(&path).unwrap().as_slice(),bytes.as_ref());
    let (source,_)=mousedraw_mds::load_with_limit(path,CAP,&ctx).unwrap();
    assert_eq!(source.dimensions(),[18,13]);
    assert_eq!(red(&source),1079);
    assert_eq!(source.active_layer().pixels.pixel(17,12),[113,63,50789,0]);
    assert_eq!(d.editor.revision(),revision);
    assert_eq!(red(d.editor.doc()),61_201);
    assert!(d.editor.undo());
    assert_eq!(red(d.editor.doc()),initial);
    assert_eq!(d.editor.doc().dimensions(),[8,6]);
}

#[test]
fn opening_an_old_crop_can_return_the_exact_snapshot_and_restore_as_one_undoable_edit(){
    use mousedraw_edits::crop;
    let dir=tempfile::tempdir().unwrap();
    let before=dir.path().join("before.mds");
    let file=dir.path().join("cropped.mds");
    let ctx=Work::standalone();
    let mut original=scene(32719);
    original.active_mut().pixels.row_mut(17,12,18)[0]=[31,60327,79,0];
    mousedraw_legacy::write(&before,&original,&[],&ctx).unwrap();
    let source=std::fs::read(&before).unwrap();
    let mut current=Document::new(5,4,Depth::Sixteen).unwrap();
    current.paper=None;
    current.active_mut().pixels.row_mut(2,1,5)[0]=[301,0,0,65535];
    current.metadata.insert("mds1.root".into(),serde_json::json!({
        "width":5,"height":4,"depth":16,
        "cropSource":{"width":18,"height":13,"data":0,"offset":{"x":3,"y":2}}
    }).to_string().into());
    current.metadata.insert("mds1.parts".into(),serde_json::json!([[source.len()]]).to_string().into());
    current.assets.insert("mds1.asset.0".into(),source.clone().into());
    mousedraw_legacy::write(&file,&current,&[],&ctx).unwrap();
    let unchanged=std::fs::read(&file).unwrap();
    let mut d=Desk::new(PathBuf::new(),false,None);
    d.gallery.open=false;
    d.open_gallery_file(file.clone());
    until(&mut d,|d|d.projects.current.source.as_ref()==Some(&file));
    assert!(d.projects.current.path.is_none());
    assert_eq!(red(d.editor.doc()),301);
    d.projects.report_open=false;
    assert!(crop::can_restore(d.editor.doc()));
    assert!(!crop::can_reveal(d.editor.doc()));
    let mut both=d.editor.doc().clone();
    crop::reframe(&mut both,[3,2],[-1,0],true,&mut mousedraw_edits::Work::new(&ctx,CAP)).unwrap();
    let list=smart::original_choices(&both,CAP,&ctx).unwrap();
    assert_eq!(list.iter().map(|(k,_)|*k).collect::<Vec<_>>(),
        [smart::Attachment::NativeCrop,smart::Attachment::LegacyCrop]);
    let current=smart::extract_original(&both,list[0].0,"x",CAP,&ctx).unwrap();
    assert_eq!(current.data,both.assets[crop::SOURCE]);
    let earlier=smart::extract_original(&both,list[1].0,"x",CAP,&ctx).unwrap();
    assert_eq!(earlier.data.as_ref(),source.as_slice());
    d.delivery("sourceOriginal");
    until(&mut d,|d|d.interchange.smart.prompt.is_some());
    assert!(matches!(&d.interchange.smart.prompt,Some(Prompt{dialog:Dialog::Confirm(item),..})
        if item.kind==smart::PayloadKind::LegacyCrop));
    let filename=approve_copy(&mut d);
    let recovered=dir.path().join(filename);
    assert!(d.interchange_save(Some(recovered.clone())));
    until(&mut d,|d|!d.interchange.busy());
    assert_eq!(std::fs::read(recovered).unwrap(),source);
    assert_eq!(red(d.editor.doc()),301);
    d.edit_pixels("恢复裁剪前工程",crop::restore);
    let start=Instant::now();
    while d.edits.busy(){
        d.tick_edits();
        assert!(start.elapsed()<Duration::from_secs(15));
        std::thread::sleep(Duration::from_millis(3));
    }
    assert_eq!(red(d.editor.doc()),32719,"{}",d.message);
    assert_eq!(d.editor.doc().dimensions(),[18,13]);
    assert_eq!(d.editor.doc().active_layer().pixels.pixel(17,12),[31,60327,79,0]);
    assert!(d.editor.undo());
    assert_eq!(red(d.editor.doc()),301);
    assert_eq!(d.editor.doc().dimensions(),[5,4]);
    assert_eq!(std::fs::read(file).unwrap(),unchanged);
}

#[test]
fn board_choices_require_an_explicit_image_and_confirmation_before_save(){
    let (mut d,_)=desk(PathBuf::new());
    let mut doc=scene(777);
    let mut photos=Vec::new();
    let mut lengths=Vec::new();
    for i in 0..2{
        let mut bytes=Vec::new();
        output::png(&mut bytes,&scene(101+i),true,CAP,&Work::standalone()).unwrap();
        photos.push(serde_json::json!({"data":i,"thumb":i,"name":format!("study {i}")}));
        lengths.push(vec![bytes.len()]);
        doc.assets.insert(format!("mds1.asset.{i}"),bytes.into());
    }
    doc.metadata.insert("mds1.parts".into(),serde_json::to_string(&lengths).unwrap().into());
    doc.metadata.insert("mds1.root".into(),serde_json::json!({"referenceBoard":{"photos":photos}}).to_string().into());
    d.editor=Editor::new(doc);
    d.delivery("sourceOriginal");
    until(&mut d,|d|d.interchange.smart.prompt.is_some());
    let mut state=std::mem::take(&mut d.interchange);
    let Some(Prompt{target,dialog:Dialog::Originals(items)})=state.smart.prompt.take()else{panic!("expected two photos")};
    assert!(target.matches(&d));
    assert_eq!(items.len(),2);
    assert_eq!(items[1].0,smart::Attachment::Reference(1));
    state.smart.original(&mut d,items[1].0).unwrap();
    d.interchange=state;
    until(&mut d,|d|d.interchange.smart.prompt.is_some());
    assert!(!d.requests.iter().any(|r|matches!(r,Request::SaveAs{..})));
    assert!(matches!(&d.interchange.smart.prompt,Some(Prompt{dialog:Dialog::Confirm(item),..})
        if item.kind==smart::PayloadKind::Reference&&item.data==d.editor.doc().assets["mds1.asset.1"]));
    assert!(d.interchange_back());
    assert_eq!(red(d.editor.doc()),777);
}
