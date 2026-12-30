//! Project native color settings onto the old profile slots. Profile bytes
//! stay borrowed, even when a working space and proof share one table.
use crate::{media::Model,*};
use mousedraw_filters::icc::{self,Kind,Settings};
use serde_json::json;
use std::sync::Arc;
mod workspace;

const FIELD:&str="colorSettings";
const OPTS:&str="/extra/colorManagement";
const ROLES:[&str;2]=["/assigned","/proof/target"];
const KEYS:[&str;2]=[icc::ASSIGNED,icc::TARGET];
const BAD:&str="无法将工程色彩与 ICC 文件无损对应到旧版，请保留 MDS 2 原稿";
const MAX_SETTINGS:usize=64<<10;

pub(crate) fn snapshot_record(root:&Value,budget:&mut Budget)->Result<Arc<str>>{
    // This is read back by both the native viewer and the legacy settings
    // parser. Never produce a record the viewer would silently skip.
    let bytes=workspace::data(root,budget)?;
    if bytes.len()>8<<20{return Err(BAD.into());}
    budget.spend(bytes.len())?;
    Ok(String::from_utf8(bytes).map_err(|_|BAD)?.into())
}

#[derive(Default)]
pub(crate) struct Projection<'a> {
    pub extra:Vec<&'a [u8]>,
    pub original:Vec<usize>,
}

pub(crate) fn native_assets(doc:&Document)->usize {
    KEYS.iter().filter(|&&k|doc.assets.contains_key(k)).count()
}
fn active(doc:&Document)->bool {
    doc.metadata.contains_key(icc::SETTINGS) || native_assets(doc)>0
}

fn optional_settings(doc:&Document)->Result<Option<Settings>> {
    let Some(raw)=doc.metadata.get(icc::SETTINGS) else {return Ok(None)};
    if raw.len()>MAX_SETTINGS {return Err(BAD.into());}
    let source:Value=serde_json::from_str(raw).map_err(|_|BAD)?;
    let settings=Settings::read(doc).map_err(|_|BAD)?;
    // Accept the defaults the native reader supplies for absent fields,
    // but never reinterpret an unknown setting on a round trip.
    fn matches_record(input:&Value,known:&Value)->bool {
        if let Some(map)=input.as_object() {
            map.iter().all(|(k,v)|known.get(k).is_some_and(|other|matches_record(v,other)))
        } else {
            input==known
        }
    }
    if !matches_record(&source,&serde_json::to_value(&settings).map_err(|_|BAD)?) {
        return Err(BAD.into());
    }
    for (index,p) in [&settings.assigned,&settings.target].into_iter().enumerate() {
        let data=doc.assets.get(KEYS[index]);
        if matches!(p.kind,Kind::None|Kind::Coated) {
            if data.is_some() {return Err(BAD.into());}
            continue;
        }
        let bytes=data.ok_or(BAD)?;
        let space=media::profile(bytes)?;
        if (space==Model::Cmyk)!=(p.kind==Kind::Print) {return Err(BAD.into());}
        if !matches!(p.kind,Kind::Custom|Kind::Print) {
            // Reject stale assignments. Timestamp and profile-ID header
            // words may change when regenerating the same built-in data.
            let generated=p.bytes().map_err(|_|BAD)?;
            if generated.len()!=bytes.len() || generated[..24]!=bytes[..24]
                || generated[36..84]!=bytes[36..84] || generated[100..]!=bytes[100..]
            {return Err(BAD.into());}
        }
    }
    Ok(Some(settings))
}

fn object(v:&mut Value)->Result<&mut Value> {
    if v.is_null(){*v=json!({});}
    if !v.is_object(){return Err(BAD.into());}
    Ok(v)
}

fn role<'a>(
    role:&mut Value,model:Model,name:Option<&str>,bytes:&'a [u8],
    previous:&[(usize,&[u8])],start:usize,p:&mut Projection<'a>
)->Result<()> {
    // Reuse the same logical attachment when both roles refer to it. Only
    // compare against verified profile slots, never unrelated opaque data.
    let index=previous.iter().find(|(_,data)|*data==bytes).map(|&(id,_)|id)
        .unwrap_or_else(||start+p.extra.iter().position(|v|*v==bytes).unwrap_or_else(||{
            p.extra.push(bytes);
            p.extra.len()-1
        }));
    let dest=object(role)?;
    dest["id"]=json!("icc");
    dest["attachment"]=json!(index);
    dest["space"]=json!(if model==Model::Rgb{"RGB"}else{"CMYK"});
    if let Some(label)=name {
        dest["name"]=json!(label);
    } else if !dest["name"].is_string() {
        dest["name"]=json!("ICC");
    }
    Ok(())
}

fn spots(color:&mut Value,settings:&Settings,doc:&Document)->Result<()> {
    let mut old=match color["samples"].take() {
        Value::Array(items)=>items,
        Value::Null=>vec![],
        _=>return Err(BAD.into()),
    };
    let mut points=Vec::new();
    for (i,spot) in settings.samples.iter().enumerate() {
        let mut item=old.get_mut(i).map(Value::take).unwrap_or(Value::Null);
        object(&mut item)?;
        for (axis,x,n) in [("x",spot.x,doc.width),("y",spot.y,doc.height)] {
            let same=item[axis].as_f64().is_some_and(|u|(0.0..=1.0).contains(&u)
                && ((u*n as f64).floor() as u32).min(n-1)==x);
            if !same {item[axis]=json!((x as f64+0.5)/n as f64);}
        }
        item["size"]=json!(spot.size);
        points.push(item);
    }
    color["samples"]=Value::Array(points);
    Ok(())
}

pub(crate) fn project<'a>(doc:&'a Document,root:&mut Value,start:usize)->Result<Projection<'a>> {
    let mut projection=Projection::default();
    if !active(doc){return Ok(projection);}
    let settings=optional_settings(doc)?;
    let color=object(&mut object(&mut root["extra"])?["colorManagement"])?;
    let mut previous=Vec::new();
    for path in ROLES {
        if let Some(id)=color.pointer(path).filter(|v|v["id"]=="icc") {
            let n=count(&id["attachment"])?;
            let bytes=doc.assets.get(&assets::key(n)).ok_or(BAD)?.as_ref();
            media::profile(bytes)?;
            previous.push((n,bytes));
            projection.original.push(n);
        }
    }
    if let Some(bytes)=doc.assets.get(icc::ASSIGNED) {
        if media::profile(bytes)?!=Model::Rgb {return Err(BAD.into());}
        role(&mut color["assigned"],Model::Rgb,settings.as_ref().map(|s|s.assigned.name.as_str()),
            bytes,&previous,start,&mut projection)?;
    } else if settings.is_some() {
        // Unassign explicitly. Don't discard a future extension carried
        // by an old profile we can no longer describe.
        if color["assigned"].as_object().is_some_and(|m|m.keys().any(|k|
            !matches!(k.as_str(),"id"|"name"|"space"|"attachment"))) {
            return Err(BAD.into());
        }
        color.as_object_mut().ok_or(BAD)?.remove("assigned");
    }
    if let Some(bytes)=doc.assets.get(icc::TARGET) {
        let proof=object(&mut color["proof"])?;
        role(&mut proof["target"],media::profile(bytes)?,settings.as_ref().map(|s|s.target.name.as_str()),
            bytes,&previous,start,&mut projection)?;
        if let Some(s)=&settings {
            proof["intent"]=json!(s.intent);
            proof["bpc"]=json!(s.compensate);
            proof["paper"]=json!(s.paper);
            proof["blackInk"]=json!(s.ink||s.paper);
            proof["strength"]=json!(s.strength.max(1));
            let [r,g,b]=s.warning;
            proof["warning"]=json!(format!("#{r:02x}{g:02x}{b:02x}"));
        }
    }
    // Synthetic print simulation is a native display preference. It has
    // no matching device profile. Preserve any old proof record verbatim.
    if let Some(settings)=&settings {
        color["embed"]=json!(settings.embed);
        spots(color,settings,doc)?;
    }
    Ok(projection)
}

fn checksum(data:&[u8])->String {format!("{:x}",Sha256::digest(data))}

pub(crate) fn bind(root:&mut Value,doc:&Document,budget:&Budget)->Result<()> {
    if !active(doc){return Ok(());}
    let visible=root.pointer(OPTS).ok_or(BAD)?;
    // Compare the exact parsed representation a reader obtains after
    // reading the serialized numbers (notably normalized sample centers).
    let visible=workspace::normalized(visible,&mut Budget(budget.0))?;
    let hashes=KEYS.map(|key|doc.assets.get(key).map(|b|checksum(b)));
    root[manifest::STATE][FIELD]=json!({
        "version":1,"visible":visible,"hashes":hashes,
        "settings":doc.metadata.get(icc::SETTINGS).map(|s|s.as_ref())
    });
    Ok(())
}

// A legacy editor may replace either the metadata or just the bytes under
// an existing attachment number. Restore only an exact, self-consistent
// native record. Never overwrite a later authoring decision.
pub(crate) fn restore(
    doc:&mut Document,root:&Value,budget:&mut Budget,warnings:&mut Vec<String>,
)->Result<()> {
    let marker=&root[manifest::STATE][FIELD];
    if marker["version"]!=1 {return Ok(());}
    let settings=marker["settings"].as_str();
    let color=root.pointer(OPTS).unwrap_or(&Value::Null);
    let mut scratch=Budget(budget.0);
    scratch.spend(doc.assets.len()*128+(512<<10))?;
    if let Some(text)=settings.filter(|s|s.len()<=MAX_SETTINGS)
        && let Err(reason)=directory::reserve_json(text.as_bytes(),&mut scratch)
    {
        if reason==BUDGET {return Err(reason);}
        warnings.push("原生校样记录不完整，已使用旧版工程的色彩设置".into());
        return Ok(());
    }
    let data=workspace::data(color,&mut scratch)?;
    directory::reserve_json(&data,&mut scratch)?;
    let verify=||->Result<Document>{
        if marker["visible"]!=checksum(&data) || marker["hashes"].as_array().is_none_or(|a|a.len()!=2) {
            return Err(BAD.into());
        }
        let mut probe=Document::new(doc.width,doc.height,doc.depth)?;
        probe.assets=doc.assets.clone();
        if let Some(settings)=settings {
            if settings.len()>MAX_SETTINGS {return Err(BAD.into());}
            probe.metadata.insert(icc::SETTINGS.into(),Arc::from(settings));
        } else if !marker["settings"].is_null() {return Err(BAD.into());}
        for (i,path) in ROLES.into_iter().enumerate() {
            let hash=&marker["hashes"][i];
            if hash.is_null() {continue;}
            let role=color.pointer(path).filter(|v|v["id"]=="icc").ok_or(BAD)?;
            let n=count(&role["attachment"])?;
            let bytes=doc.assets.get(&assets::key(n)).ok_or(BAD)?;
            if bytes.len()>icc::MAX_BYTES || *hash!=checksum(bytes){return Err(BAD.into());}
            probe.assets.insert(KEYS[i].into(),bytes.clone());
        }
        let mut check=json!({"extra":{}});
        check["extra"]["colorManagement"]=color.clone();
        let projected=project(&probe,&mut check,doc.assets.len())?;
        if !active(&probe)||!projected.extra.is_empty()||check.pointer(OPTS)!=Some(color) {return Err(BAD.into());}
        Ok(probe)
    };
    match verify() {
        Ok(probe)=>{
            budget.spend(settings.map_or(0,str::len)+1024)?;
            doc.metadata.extend(probe.metadata);
            for key in KEYS {
                if let Some(data)=probe.assets.get(key){doc.assets.insert(key.into(),data.clone());}
            }
        }
        Err(_)=>warnings.push("色彩配置或嵌入的 ICC 已更改，已沿用旧版工程中的色彩设置并跳过原生校样记录".into()),
    }
    Ok(())
}
