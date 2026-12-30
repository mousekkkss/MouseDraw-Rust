//! Merge one session snapshot into a live document. Existing live siblings
//! can still depend on the newer version of an asset with the same name.
use super::*;

const CONFLICT:&str="图层引用的原件与当前工程不同，请由快照新建工程，以保留两个版本";

fn identical(x:&Arc<[u8]>,y:&Arc<[u8]>,ctx:&Context)->Result<bool>{
    if Arc::ptr_eq(x,y){return Ok(true);}
    if x.len()!=y.len(){return Ok(false);}
    for (a,b) in x.chunks(256<<10).zip(y.chunks(256<<10)){
        ctx.checkpoint()?;
        if a!=b{return Ok(false);}
    }
    Ok(true)
}
fn shared(host:&Document,key:&str,bytes:&Arc<[u8]>,ctx:&Context)->Result<bool>{
    let Some(other)=host.assets.get(key)else{return Ok(false);};
    identical(other,bytes,ctx)
}

fn instance(point:&Document,host:&mut Document,layer:&mut Layer,ctx:&Context)->Result<()>{
    if !layer.metadata.contains_key(META){return Ok(());}
    let mut item=source::parse(layer)?;
    let key=item.key();
    let data=point.assets.get(&key).ok_or(BAD)?;
    if shared(host,&key,data,ctx)?{return Ok(());}
    if data.len()>MAX_SOURCE||source::hash(data,ctx)?!=item.digest{return Err(BAD.into());}
    if host.assets.contains_key(&key){
        item.id=source::unique(host);
        item.linked=false;
        let json=serde_json::to_string(&item).map_err(|_|BAD)?;
        layer.metadata.insert(META.into(),json.into());
    }
    host.assets.insert(item.key(),data.clone());
    Ok(())
}

// PSD blocks are namespaced by their owner at import. Layer duplication
// can share that namespace. A restored older block gets a private label;
// the digest is a lookup hint and never substitutes for byte equality.
fn named(host:&mut Document,key:&str,data:&Arc<[u8]>,ctx:&Context)->Result<String>{
    if shared(host,key,data,ctx)?{return Ok(key.to_owned());}
    if !host.assets.contains_key(key){
        host.assets.insert(key.to_owned(),data.clone());
        return Ok(key.to_owned());
    }
    let prefix=if key.starts_with("psd.block."){"psd.block."}
        else if key.starts_with("psd.extra."){"psd.extra."}else{return Err(CONFLICT.into());};
    let suffix=key[prefix.len()..].split_once('.').ok_or(BAD)?.1;
    let digest=source::hash(data,ctx)?;
    let seed=u64::from_str_radix(&digest[..16],16).map_err(|_|BAD)?|(1<<63);
    for i in 0..128{
        let owner=seed.wrapping_add(i);
        if owner==0||host.layer(owner).is_some(){continue;}
        let candidate=format!("{prefix}{owner}.{suffix}");
        if shared(host,&candidate,data,ctx)?{return Ok(candidate);}
        if !host.assets.contains_key(&candidate){
            host.assets.insert(candidate.clone(),data.clone());
            return Ok(candidate);
        }
    }
    Err(CONFLICT.into())
}

fn imported(point:&Document,host:&mut Document,layer:&mut Layer,ctx:&Context)->Result<()>{
    let mut keys=BTreeSet::new();
    extras::psd_assets(point,layer,&mut keys)?;
    let mut remap=BTreeMap::new();
    for key in keys{
        ctx.checkpoint()?;
        let new=named(host,&key,point.assets.get(&key).ok_or(BAD)?,ctx)?;
        if new!=key{remap.insert(key,new);}
    }
    for (role,raw) in &mut layer.metadata{
        let old=raw.as_ref();
        if !remap.is_empty()&&role=="psd.tagged"{
            let mut v:Value=serde_json::from_str(old).map_err(|_|BAD)?;
            for name in v["keys"].as_array_mut().ok_or(BAD)?{
                if let Some(s)=remap.get(name.as_str().ok_or(BAD)?){*name=Value::String(s.clone());}
            }
            *raw=v.to_string().into();
        }else if !remap.is_empty()&&role.starts_with("psd.outside."){
            let label=serde_json::from_str::<String>(old).map_err(|_|BAD)?;
            if let Some(s)=remap.get(&label){*raw=serde_json::json!(s).to_string().into();}
        }else if let Some(key)=extras::edge(role,old){
            named(host,&key,point.assets.get(&key).ok_or(BAD)?,ctx)?;
        }else if matches!(role.as_str(),"interchange.source"|"interchange.profile")&&old.len()<=128
            &&let Ok(key)=serde_json::from_str::<String>(old)
            &&(matches!(key.as_str(),io::ORIGINAL_KEY|"interchange.svg")||key.starts_with("interchange.profile."))
            &&let Some(data)=point.assets.get(&key){
            named(host,&key,data,ctx)?;
        }
    }
    Ok(())
}

/// Install a single layer captured by isolate_layer. Keep the live group's
/// parent, clipping chain and layer links. A deleted layer returns as a
/// detached root. Neither document is mutated on error.
pub fn restore_layer(point:Document,mut host:Document,cap:usize,ctx:&Context)->Result<Document>{
    ctx.checkpoint()?;
    point.validate()?;
    if point.dimensions()!=host.dimensions()||point.depth!=host.depth{
        return Err("图层快照与当前画布的尺寸或位深不同，请由快照新建工程".into());
    }
    let id=point.active;
    let mut layer=point.active_layer().clone();
    if point.layers.len()!=1||layer.group||effect::adjustment(&layer){return Err(BAD.into());}
    if let Some(dest)=host.layer(id){
        if dest.group{return Err("原图层已变为图层组，请由快照新建工程".into());}
        layer.clip=dest.clip;layer.link=dest.link;layer.parent=dest.parent;
    }else{
        if host.layers.len()>=canvas::MAX_LAYERS{return Err("图层数量已达上限".into());}
        layer.clip=false;layer.link=None;layer.parent=None;
    }
    let plan=io::legacy_originals::restore_sources(&point,&host,cap,ctx)?;
    for (_,row) in plan.rows{layer.metadata.insert(effect::OLD_ROW.into(),row);}
    host.metadata.extend(plan.metadata);
    host.assets.extend(plan.assets);
    host.planes.extend(plan.planes);
    instance(&point,&mut host,&mut layer,ctx)?;
    imported(&point,&mut host,&mut layer,ctx)?;
    let prefix=effect::plane_prefix(id);
    let vector=vector_mask::key(id);
    if layer.metadata.contains_key(vector_mask::BASE)&&!point.planes.contains_key(&vector){return Err(BAD.into());}
    host.planes.retain(|k,_|!k.starts_with(&prefix)&&*k!=vector);
    for (k,v) in point.planes{
        if k.starts_with(&prefix)||k==vector{host.planes.insert(k,v);}
    }
    if let Some(dest)=host.layer_mut(id){*dest=layer;}else{host.layers.push(layer);}
    host.active=id;host.edit_mask=false;
    content::restored_identity(&mut host,id,cap,ctx)?;
    host.canonicalize()?;
    host.validate()?;
    ctx.checkpoint()?;
    Ok(host)
}
