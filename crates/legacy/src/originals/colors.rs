//! Color context for an isolated layer or merged snapshot. Never carry
//! the entire parent manifest merely to keep its working space.
use super::*;
use mousedraw_filters::icc;
use std::collections::BTreeMap;

const KEYS:[&str;2]=[icc::ASSIGNED,icc::TARGET];
const BAD_COLOR:&str="无法核对快照的工作空间或校样配置，请先保存完整文档";

/// Copy both native ICC roles or the old color record into a fresh snapshot.
/// Legacy profile identifiers are relative to the destination attachment table.
/// Existing settings in an unrelated destination are never overwritten.
pub fn snapshot_colors(source:&Document,target:&mut Document,cap:usize,ctx:&Context)->Result<()>{
    ctx.checkpoint()?;
    if target.metadata.contains_key(manifest::ROOT)||target.metadata.contains_key(icc::SETTINGS)
        ||KEYS.iter().any(|k|target.assets.contains_key(*k)){
        return Err(BAD_COLOR.into());
    }
    let mut additions=BTreeMap::new();
    let mut settings=BTreeMap::new();
    for key in KEYS{
        if let Some(data)=source.assets.get(key){
            if data.len()>icc::MAX_BYTES{return Err(BAD_COLOR.into());}
            additions.insert(key.to_owned(),data.clone());
        }
    }
    if let Some(raw)=source.metadata.get(icc::SETTINGS){
        if raw.len()>64<<10{return Err(BAD_COLOR.into());}
        let mut budget=Budget(cap);
        directory::reserve_json(raw.as_bytes(),&mut budget)?;
        // Verify all required external roles. Preserve original metadata
        // and profile byte order rather than regenerating an ICC by name.
        icc::Settings::read(source)?;
        settings.insert(icc::SETTINGS.to_owned(),raw.clone());
    }else if source.metadata.get(manifest::ROOT).is_some_and(|s|s.contains("colorManagement")){
        let mut budget=Budget(cap);
        let mut root=directory(source,&mut budget,ctx)?;
        let mut color=root.pointer_mut("/extra/colorManagement").map(Value::take).unwrap_or_default();
        if !color.is_null(){
            if !color.is_object(){return Err(BAD_COLOR.into());}
            let mut ids=Vec::new();
            for path in ["/assigned","/proof/target"]{
                let Some(v)=color.pointer(path).filter(|v|!v.is_null())else{continue;};
                if v["id"]=="icc"{
                    let id=count(&v["attachment"])?;
                    if !ids.contains(&id){ids.push(id);}
                }else if !v["attachment"].is_null(){return Err(BAD_COLOR.into());}
            }
            if !ids.is_empty(){
                exclusive(root,source,&ids,&mut budget,ctx)?;
                let table=parts(source,&mut budget)?;
                let mut new=layers::index(target,&mut budget)?;
                if new.len()+ids.len()>2048{return Err(RANGE.into());}
                let mut remap=BTreeMap::new();
                for id in ids{
                    ctx.checkpoint()?;
                    let profile=find(source,&table,id,icc::MAX_BYTES)?;
                    let model=media::profile(profile)?;
                    let slot=new.len();
                    let key=assets::key(slot);
                    if target.assets.contains_key(&key){return Err(BAD_COLOR.into());}
                    let mut chunks=Vec::new();
                    for n in table[id].as_array().ok_or(DAMAGED)?{chunks.push(count(n)?);}
                    budget.spend(chunks.len()*32+256)?;
                    new.push(chunks);
                    additions.insert(key,profile.clone());
                    remap.insert(id,(slot,model));
                }
                for path in ["/assigned","/proof/target"]{
                    let Some(v)=color.pointer_mut(path).filter(|v|v["id"]=="icc")else{continue;};
                    let (slot,model)=*remap.get(&count(&v["attachment"])?).ok_or(DAMAGED)?;
                    if path=="/assigned"&&model!=media::Model::Rgb{return Err(BAD_COLOR.into());}
                    v["attachment"]=Value::from(slot);
                }
                if new.iter().map(Vec::len).sum::<usize>()>MAX_REFS*4{return Err(RANGE.into());}
                let text=serde_json::to_string(&new).map_err(|_|BAD_COLOR)?;
                if text.len()>HEAD_LIMIT{return Err(RANGE.into());}
                settings.insert(assets::PARTS.to_owned(),Arc::from(text));
            }
            let mut reduced=serde_json::json!({"extra":{}});
            reduced["extra"]["colorManagement"]=color;
            let raw=profiles::snapshot_record(&reduced,&mut budget)?;
            settings.insert(manifest::ROOT.to_owned(),raw);
        }
    }
    ctx.checkpoint()?;
    target.assets.extend(additions);
    target.metadata.extend(settings);
    Ok(())
}

#[cfg(test)]
mod tests{
    use super::*;
    use icc::{Kind,Profile,Settings};
    use mousedraw_canvas::Depth;
    use serde_json::json;

    const CAP:usize=16<<20;
    fn sheet()->Document{Document::new(8,6,Depth::Sixteen).unwrap()}
    fn old()->Document{
        let mut d=sheet();
        let profile=Profile::builtin(Kind::P3).bytes().unwrap();
        let choice=json!({"id":"icc","name":"工作空间","attachment":0});
        let raw=json!({
            "extra":{"colorManagement":{"assigned":choice,"embed":false,
                "proof":{"target":choice,"intent":2,"paper":true},"nextVersion":[13,57]},
                "another":{"private":true}},
            "referenceBoard":{"photos":[{"data":1}]}
        });
        d.metadata.insert(manifest::ROOT.into(),raw.to_string().into());
        d.metadata.insert(assets::PARTS.into(),json!([[profile.len()],[4]]).to_string().into());
        d.assets.insert(assets::key(0),profile);
        d.assets.insert(assets::key(1),vec![17,49,33,14].into());
        d
    }
    #[test]
    fn snapshot_combines_colour_and_rebased_strips_without_the_photo(){
        let ctx=Context::standalone();
        let mut src=old();
        let mut root=serde_json::from_str::<Value>(&src.metadata[manifest::ROOT]).unwrap();
        root["width"]=8.into();root["height"]=6.into();root["depth"]=16.into();
        root["margins"]=json!({"1":[{"x":-2,"y":1,"w":2,"h":1,"attachment":2}]});
        src.metadata.insert(manifest::ROOT.into(),root.to_string().into());
        let n=src.assets[&assets::key(0)].len();
        src.metadata.insert(assets::PARTS.into(),json!([[n],[4],[5,5]]).to_string().into());
        src.assets.insert(assets::key(2),vec![0,8,99,4,0,0,1,2,3,0].into());
        src.planes.insert(manifest::plane_key(1),Default::default());
        src.active_mut().metadata.insert(manifest::ROW.into(),
            json!({"image":0,"smart":{"source":1,"matrix":[1,0,0,1,0,0]}}).to_string().into());
        let mut target=sheet();
        snapshot_colors(&src,&mut target,CAP,&ctx).unwrap();
        let plan=layer_sources(&src,&src.layers,&target,false,CAP,&ctx).unwrap();
        target.assets.extend(plan.assets);
        target.metadata.extend(plan.metadata);
        target.planes.extend(plan.planes);
        target.layers=src.layers.clone();
        for (i,raw) in plan.rows{target.layers[i].metadata.insert(manifest::ROW.into(),raw);}
        let out=mousedraw_mds::decode_with_limit(&mousedraw_mds::encode(&target,1,&ctx).unwrap(),CAP,&ctx).unwrap();
        let raw=serde_json::from_str::<Value>(&out.metadata[manifest::ROOT]).unwrap();
        assert!(raw.get("referenceBoard").is_none());
        assert_eq!(out.assets.len(),2);
        assert_eq!(raw["extra"]["colorManagement"]["assigned"]["attachment"],0);
        assert_eq!(raw["margins"]["1"][0]["attachment"],1);
        assert_eq!(out.assets[&assets::key(1)],src.assets[&assets::key(2)]);
        let pixels=expand_plane(&out,1,CAP,&ctx).unwrap();
        assert_eq!(pixels.origin,[-2,1]);
        assert_eq!(pixels.pixels.pixel(0,0),[0x801,0x6302,0x403,0]);
        assert_eq!(Settings::read(&out).unwrap().assigned.bytes().unwrap(),src.assets[&assets::key(0)]);
    }

    #[test]
    fn legacy_assignment_and_proof_share_one_rebased_slot_without_the_reference_board(){
        let src=old();
        let mut target=sheet();
        target.metadata.insert(assets::PARTS.into(),"[[3]]".into());
        target.assets.insert(assets::key(0),vec![42,26,17].into());
        let ctx=Context::standalone();
        snapshot_colors(&src,&mut target,CAP,&ctx).unwrap();
        assert!(Arc::ptr_eq(&target.assets[&assets::key(1)],&src.assets[&assets::key(0)]));
        let raw=mousedraw_mds::encode(&target,1,&ctx).unwrap();
        let out=mousedraw_mds::decode_with_limit(&raw,CAP,&ctx).unwrap();
        assert_eq!(out.assets.len(),2);
        assert_eq!(&*out.assets[&assets::key(0)],&[42,26,17]);
        let root:Value=serde_json::from_str(&out.metadata[manifest::ROOT]).unwrap();
        let opts=&root["extra"]["colorManagement"];
        assert_eq!(opts["assigned"]["attachment"],1);
        assert_eq!(opts["proof"]["target"]["attachment"],1);
        assert_eq!(opts["nextVersion"],json!([13,57]));
        assert!(root.get("referenceBoard").is_none()&&root["extra"].get("another").is_none());
        let cfg=Settings::read(&out).unwrap();
        assert!(!cfg.embed&&cfg.paper);
        assert_eq!(cfg.intent,2);
        assert_eq!(cfg.assigned.bytes().unwrap(),src.assets[&assets::key(0)]);
        assert_eq!(cfg.target.bytes().unwrap(),src.assets[&assets::key(0)]);
    }
    #[test]
    fn a_shared_photo_or_invalid_directory_never_partially_changes_the_snapshot(){
        let mut src=old();
        let mut out=sheet();
        let ctx=Context::standalone();
        assert!(snapshot_colors(&src,&mut out,100,&ctx).is_err());
        let mut root:Value=serde_json::from_str(&src.metadata[manifest::ROOT]).unwrap();
        root["referenceBoard"]["photos"][0]["data"]=json!(0);
        src.metadata.insert(manifest::ROOT.into(),root.to_string().into());
        assert!(snapshot_colors(&src,&mut out,CAP,&ctx).is_err());
        assert!(out.assets.is_empty()&&out.metadata.is_empty());
    }
    #[test]
    fn native_snapshots_share_both_profiles_without_reencoding_or_overwriting_an_existing_one(){
        let mut src=sheet();
        let assigned=Profile::builtin(Kind::Adobe);
        let proof=Profile::import(Profile::builtin(Kind::P3).bytes().unwrap(),"校样").unwrap();
        let cfg=Settings{assigned,target:proof,..Default::default()};
        cfg.apply(&mut src).unwrap();
        let mut out=sheet();
        let ctx=Context::standalone();
        snapshot_colors(&src,&mut out,CAP,&ctx).unwrap();
        for key in KEYS{assert!(Arc::ptr_eq(&src.assets[key],&out.assets[key]));}
        assert_eq!(Settings::read(&out).unwrap(),cfg);
        assert!(snapshot_colors(&src,&mut out,CAP,&ctx).is_err());
    }
}
