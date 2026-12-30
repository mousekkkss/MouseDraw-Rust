//! Keep only attachments addressed by the selected layers. Metadata titles,
//! unknown extensions and unrelated document assets cannot grant access.
use super::*;
use canvas::history::comps::EDGE_PREFIX;

fn digest(s:&str)->bool{
    s.len()==64&&s.bytes().all(|c|c.is_ascii_hexdigit())
}
pub(super) fn edge(key:&str,raw:&str)->Option<String>{
    let role=key.strip_prefix(EDGE_PREFIX)?;
    if !matches!(role,"pixels"|"mask"|"vector"|"fx.source")
        &&!["fx.mask.","fx.depth."].iter().any(|prefix|
            role.strip_prefix(*prefix).is_some_and(|s|s.parse::<usize>().is_ok())){return None;}
    let hash=raw.strip_prefix('"')?.strip_suffix('"')?;
    digest(hash).then(||format!("{EDGE_PREFIX}{hash}"))
}

#[derive(Deserialize)]
struct Tags{keys:Vec<String>,hash:String,size:[u32;2]}

fn owned(d:&Document,l:&Layer,metadata:&str,id:u64)->bool{
    // Duplicates may still share the original tagged blocks. If the owner
    // exists, the copy must carry the same registration as that owner.
    id!=0&&(id==l.id||d.layer(id).is_none_or(|owner|
        owner.metadata.get(metadata)==l.metadata.get(metadata)))
}

pub(super) fn psd_assets(d:&Document,l:&Layer,keys:&mut BTreeSet<String>)->Result<()>{
    let key="psd.tagged";
    if let Some(raw)=l.metadata.get(key){
        if raw.len()>65536{return Err(BAD.into());}
        let tags:Tags=serde_json::from_str(raw).map_err(|_|BAD)?;
        if tags.keys.len()>128||!digest(&tags.hash)||tags.size.contains(&0){return Err(BAD.into());}
        for label in tags.keys{
            let tail=label.strip_prefix("psd.block.").ok_or(BAD)?;
            let (id,block)=tail.split_once('.').ok_or(BAD)?;
            let (index,tag)=block.split_once('.').ok_or(BAD)?;
            if !owned(d,l,key,id.parse().map_err(|_|BAD)?)||index.parse::<usize>().map_err(|_|BAD)?>=128
                ||tag.len()!=4||!tag.is_ascii()||!d.assets.contains_key(&label){return Err(BAD.into());}
            keys.insert(label);
        }
    }
    for (role,raw) in &l.metadata{
        let Some(id)=role.strip_prefix("psd.outside.")else{continue;};
        if raw.len()>128||id.parse::<i16>().is_err(){return Err(BAD.into());}
        let label=serde_json::from_str::<String>(raw).map_err(|_|BAD)?;
        let (owner,channel)=label.strip_prefix("psd.extra.").and_then(|s|s.split_once('.')).ok_or(BAD)?;
        if id!=channel||!owned(d,l,role,owner.parse().map_err(|_|BAD)?)||
            !d.assets.get(&label).is_some_and(|b|b.starts_with(b"MXP1")){return Err(BAD.into());}
        keys.insert(label);
    }
    Ok(())
}

pub(super) const LOCAL:[&str;3]=["interchange.source","interchange.profile","interchange.camera.v1"];
const OUTSIDE:&str="psd.outside.";

/// The editable expansion has no namespace for a child's document-level
/// settings, channels or imported containers. Never merge those implicitly.
pub(super) fn prepare(scene:&mut Document)->Result<bool>{
    let mut backup=scene.selection.is_some()||scene.edit_mask||!scene.metadata.is_empty();
    let mut planes=BTreeSet::new();
    let mut assets=BTreeSet::new();
    for l in &scene.layers{
        backup|=l.metadata.contains_key(effect::OLD_ROW)||l.metadata.contains_key("psd.tagged")
            ||LOCAL.iter().any(|k|l.metadata.contains_key(*k))
            ||l.metadata.keys().any(|k|k.starts_with(OUTSIDE)||k.starts_with("mousedraw.crop."));
        if l.metadata.contains_key(META){assets.insert(source::parse(l)?.key());}
        if l.metadata.contains_key(vector_mask::BASE){planes.insert(vector_mask::key(l.id));}
        if l.metadata.contains_key(effect::STACK){
            let prefix=effect::plane_prefix(l.id);
            for (name,_) in scene.planes.range(prefix.clone()..).take_while(|(k,_)|k.starts_with(&prefix)){
                planes.insert(name.clone());
            }
        }
        for (k,v) in &l.metadata{
            if let Some(name)=edge(k,v){assets.insert(name);}
        }
    }
    backup|=scene.planes.keys().any(|k|!planes.contains(k))||scene.assets.keys().any(|k|!assets.contains(k));
    if planes.iter().any(|k|!scene.planes.contains_key(k))||assets.iter().any(|k|!scene.assets.contains_key(k)){
        return Err(BAD.into());
    }
    // The separately validated legacy plan owns its own COW references.
    // Drop all other document planes before projecting into parent space.
    scene.planes.retain(|k,_|planes.contains(k));
    Ok(backup)
}

pub(super) fn clear_local(l:&mut Layer){
    for role in LOCAL{l.metadata.remove(role);}
    l.metadata.remove("psd.tagged");
    l.metadata.retain(|k,_|!k.starts_with(OUTSIDE));
    l.forget_exterior(false);
    l.forget_exterior(true);
}

pub(super) fn project_fill(l:&mut Layer,m:Matrix)->Result<()>{
    let mut spec=mousedraw_fill::open(l)?;
    spec.project(m.0)?;
    let mut row:Value=serde_json::from_str(l.metadata.get(effect::OLD_ROW).ok_or(BAD)?).map_err(|_|BAD)?;
    let data=row.get_mut("gradient").and_then(Value::as_object_mut).ok_or(BAD)?;
    for (key,point) in [("start",spec.start),("end",spec.end),("axis",spec.axis)]{
        data.insert(key.into(),serde_json::json!(point));
    }
    if let Some(p)=spec.perspective{data.insert("perspective".into(),serde_json::json!(p));}
    else{data.remove("perspective");}
    let raw=row.to_string();
    if raw.len()>8<<20{return Err(LIMIT.into());}
    l.metadata.insert(effect::OLD_ROW.into(),raw.into());
    Ok(())
}

pub(super) fn links(parent:&Document,scene:&Document)->Result<BTreeMap<u64,u64>>{
    let occupied=parent.layers.iter().filter_map(|l|l.link).collect::<BTreeSet<_>>();
    let mut ids=(1..=u64::MAX).filter(|n|!occupied.contains(n));
    let mut map=BTreeMap::new();
    let mut groups=BTreeMap::new();
    for key in scene.layers.iter().filter_map(|l|l.link){*groups.entry(key).or_insert(0usize)+=1;}
    for (key,n) in groups{
        if n>1{map.insert(key,ids.next().ok_or(BAD)?);}
    }
    Ok(map)
}

pub(super) fn edges(parent:&mut Document,scene:&Document,ctx:&Context)->Result<()>{
    let mut seen=BTreeSet::new();
    for l in &scene.layers{
        for (k,raw) in &l.metadata{
            let Some(key)=edge(k,raw)else{continue;};
            if !seen.insert(key.clone()){continue;}
            let data=scene.assets.get(&key).ok_or(BAD)?;
            if let Some(old)=parent.assets.get(&key){
                if Arc::ptr_eq(old,data){continue;}
                if old.len()!=data.len(){return Err(BAD.into());}
                for (a,b) in old.chunks(256<<10).zip(data.chunks(256<<10)){
                    ctx.checkpoint()?;
                    if a!=b{return Err(BAD.into());}
                }
            }else{
                parent.assets.insert(key,data.clone());
            }
        }
    }
    Ok(())
}
