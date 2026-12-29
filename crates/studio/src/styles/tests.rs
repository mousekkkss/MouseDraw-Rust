use super::*;
use mousedraw_workset::Context as Worker;
const BUDGET:usize=128<<20;
fn draft()->Draft{
    let mut style=Style::default();
    style.add(Kind::Stroke).unwrap();
    style.items[0].set_color(false,[331,2917,44112]);
    Draft{style,opacity:16389,fill:29321,blend:Blend::Multiply}
}
fn entry(part:Part)->Preset{Preset::new("合成样式",&draft(),part).unwrap()}
#[test]
fn native_file_contains_no_catalog_or_document_identity(){
    let mut row=entry(Part::Full);row.folder="内部分类".into();row.id="row.123".into();
    let data=files::encode_one(&row).unwrap();
    let root:serde_json::Value=serde_json::from_slice(&data).unwrap();
    assert!(root.get("folder").is_none()&&root.get("id").is_none());
    assert_eq!(root["version"],1);
    let loaded=files::decode_one(&data).unwrap();
    assert_eq!(loaded.draft,row.draft);
    assert_eq!(loaded.draft.style.items[0].color_words(false),[331,2917,44112]);
    let mut bad=root;bad["version"]=2.into();
    assert!(files::decode_one(&serde_json::to_vec(&bad).unwrap()).is_err());
}
#[test]
fn effect_only_and_blend_only_preserve_unrelated_properties(){
    let mut local=Draft{fill:17575,opacity:331,blend:Blend::LinearBurn,..Default::default()};
    local.style.add(Kind::Watercolor).unwrap();local.style.angle=64.;
    let applied=local.combine(&entry(Part::Effects),false,true).unwrap();
    assert_eq!((applied.fill,applied.opacity,applied.blend),(17575,331,Blend::LinearBurn));
    assert_eq!(applied.style.angle,64.);assert_eq!(applied.style.items[0].kind,Kind::Stroke);
    let rest=local.combine(&entry(Part::Blend),false,false).unwrap();
    assert_eq!(rest.fill,draft().fill);assert_eq!(rest.style.items[0].kind,Kind::Watercolor);
}
#[test]
fn stacked_effects_adapt_scale_without_reusing_ids(){
    let mut d=draft();d.style.effect_scale=0.5;
    let applied=d.combine(&entry(Part::Full),true,false).unwrap();
    assert_eq!(applied.style.items[0].size,d.style.items[0].size*2.);
    assert_ne!(applied.style.items[0].id,applied.style.items[1].id);
    for _ in d.style.items.len()..fx::MAX_EFFECTS{d.style.add(Kind::Stroke).unwrap();}
    assert!(d.combine(&entry(Part::Full),true,false).is_err());
}
#[test]
fn draft_undo_coalesces_drag_only_and_does_not_touch_document(){
    let mut history=History::new(Edit{draft:draft(),page:Page::Item(0),link:false});
    for width in [2.,4.,9.]{
        let mut edit=history.current.clone();edit.draft.style.items[0].size=width;
        assert!(history.push(edit,Some("width".into())));
    }
    assert_eq!(history.past.len(),1);
    let mut next=history.current.clone();next.insert(Step::new(Kind::Bevel),0).unwrap();next.reorder(0,1);
    assert!(history.push(next,None));assert!(history.travel(false));
    assert_eq!(history.current.draft.style.items[0].size,9.);
    assert!(history.travel(false));assert_eq!(history.current.draft,draft());
    assert!(history.travel(true));let mut clear=history.current.clone();clear.remove();
    history.push(clear,None);assert!(history.future.is_empty());assert_eq!(history.current.page,Page::Blend);
}
#[test]
fn all_stock_thumbnails_are_procedural_and_have_alpha(){
    let ctx=Worker::standalone();let list=stock::samples();assert_eq!(list.len(),10);
    for p in list{
        let image=preview::thumb(&p.draft,&ctx).unwrap();
        assert_eq!(image.size,[70,70]);assert!(image.pixels.iter().any(|c|c.a()>0),"{}",p.name);
    }
}
#[test]
fn local_catalog_publishes_atomically_and_detects_another_writer(){
    let dir=tempfile::tempdir().unwrap();let ctx=Worker::standalone();
    let (mut catalog,key)=files::load(dir.path(),BUDGET,&ctx).unwrap();assert!(key.is_none());
    catalog.add(vec![entry(Part::Full)],HOME).unwrap();
    let (mut catalog,first)=files::save(dir.path(),catalog,key,BUDGET,&ctx).unwrap();
    let stale=catalog.clone();catalog.add(vec![entry(Part::Effects)],"示例").unwrap();
    files::save(dir.path(),catalog,first,BUDGET,&ctx).unwrap();
    assert!(files::save(dir.path(),stale,first,BUDGET,&ctx).is_err());
    let (current,_)=files::load(dir.path(),BUDGET,&ctx).unwrap();assert_eq!(current.rows.len(),2);
    assert_eq!(current.rows[0].folder,"示例");assert_ne!(current.rows[0].id,current.rows[1].id);
}
#[test]
fn native_and_asl_round_trip_through_staging_without_overwrite(){
    let dir=tempfile::tempdir().unwrap();let ctx=Worker::standalone();
    let mut files=vec![];
    for format in [Format::Native,Format::Asl]{
        let path=dir.path().join(format!("style.{}",format.suffix()));
        files::export(path.clone(),format,&[entry(Part::Full)],BUDGET,&ctx).unwrap();
        let before=std::fs::read(&path).unwrap();
        assert!(files::export(path.clone(),format,&[entry(Part::Full)],BUDGET,&ctx).is_err());
        assert_eq!(std::fs::read(&path).unwrap(),before);
        files.push(path);
    }
    let broken=dir.path().join("broken.mdstyle");std::fs::write(&broken,b"{}").unwrap();files.push(broken);
    let pack=files::import(files,BUDGET,&ctx).unwrap();
    assert_eq!(pack.rows.len(),2);assert_eq!(pack.warnings.len(),1);
    assert_eq!(pack.rows[1].draft.style.items[0].kind,Kind::Stroke);
}
#[test]
fn global_light_is_an_explicit_link_and_respects_locked_ancestors(){
    let mut doc=Document::new(8,8,canvas::Depth::Sixteen).unwrap();
    let mut lit=Style::default();lit.add(Kind::DropShadow).unwrap();
    let mut group=Layer::empty(4,"组");group.group=true;group.locked=true;
    let mut a=Layer::empty(2,"甲");canvas::style::write(&mut a,&lit).unwrap();
    let mut b=Layer::empty(3,"乙");canvas::style::write(&mut b,&lit).unwrap();b.parent=Some(4);
    doc.layers.extend([a,b,group]);
    let mut draft=draft();draft.style.angle=15.;
    draft.install(&mut doc,1,false).unwrap();
    assert_eq!(canvas::style::read(&doc.layers[1]).unwrap().unwrap().angle,120.);
    draft.install(&mut doc,1,true).unwrap();
    assert_eq!(canvas::style::read(&doc.layers[1]).unwrap().unwrap().angle,15.);
    assert_eq!(canvas::style::read(&doc.layers[2]).unwrap().unwrap().angle,120.);
}
