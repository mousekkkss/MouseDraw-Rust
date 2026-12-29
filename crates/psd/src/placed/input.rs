use super::*;
struct Embedded<'a>{name:String,payload:&'a[u8]}
fn take<'a>(raw:&mut &'a[u8],n:usize)->Option<&'a[u8]>{
    let (data,rest)=raw.split_at_checked(n)?;
    *raw=rest;Some(data)
}
fn word(raw:&mut &[u8])->Option<u32>{Some(u32::from_be_bytes(take(raw,4)?.try_into().ok()?))}
fn length(raw:&mut &[u8])->Option<usize>{usize::try_from(u64::from_be_bytes(take(raw,8)?.try_into().ok()?)).ok()}
fn entry(mut raw:&[u8])->Option<(String,Embedded<'_>)>{
    if take(&mut raw,4)?!=b"liFD"||!(1..=8).contains(&word(&mut raw)?){return None;}
    let n=usize::from(take(&mut raw,1)?[0]);
    let token=std::str::from_utf8(take(&mut raw,n)?).ok()?.trim_end_matches('\0').to_owned();
    if token.is_empty(){return None;}
    let n=word(&mut raw)?as usize;
    if n>4096{return None;}
    let chars=take(&mut raw,n*2)?.chunks_exact(2).map(|p|u16::from_be_bytes([p[0],p[1]])).collect::<Vec<_>>();
    let file=String::from_utf16_lossy(&chars);
    let stem=file.rsplit_once('.').map_or(file.as_str(),|(name,_)|name);
    take(&mut raw,8)?;
    let size=length(&mut raw)?;
    if !(8..=MAX_PAYLOAD).contains(&size){return None;}
    if take(&mut raw,1)?[0]!=0{
        let mut reader=Reader::new(raw);
        reader.descriptor()?;
        raw=reader.remaining();
    }
    let payload=take(&mut raw,size)?;
    format(payload)?;
    Some((token,Embedded{name:title(stem),payload}))
}
fn links<'a>(mut raw:&'a[u8],all:&mut BTreeMap<String,Embedded<'a>>)->Option<()>{
    let mut count=0;
    while raw.len()>=8{
        count+=1;
        if count>1024{return None;}
        let n=length(&mut raw)?;
        let item=take(&mut raw,n)?;
        let padding=(4-n%4)%4;
        if !raw.is_empty(){take(&mut raw,padding)?;}
        if let Some((key,image))=entry(item)&&all.insert(key,image).is_some(){return None;}
    }
    raw.iter().all(|b|*b==0).then_some(())
}
fn metadata(l:&Layer)->Option<Vec<String>>{
    let v=l.metadata.get(extra::TAGS)?;
    if v.len()>65536{return None;}
    let value:Value=serde_json::from_str(v).ok()?;
    let out=serde_json::from_value::<Vec<String>>(value["keys"].clone()).ok()?;
    (out.len()<=128).then_some(out)
}
fn dimensions(fields:&Fields,link:&Embedded<'_>)->Option<Coord>{
    let dim=fields.get("Sz  ").and_then(object);
    let from_header=native_size(link.payload);
    let dim=if let Some(d)=dim{
        let w=numeric(d.get("Wdth")?)?;let h=numeric(d.get("Hght")?)?;
        if w.fract().abs()>1e-5||h.fract().abs()>1e-5{return None;}
        size([w.round()as u32,h.round()as u32])?
    }else{from_header?};
    if from_header.is_some_and(|n|n!=dim){return None;}
    Some(dim)
}
fn normalize(id:&str)->String{
    let value=id.replace('-',"");
    if value.len()==32&&value.bytes().all(|c|c.is_ascii_hexdigit()){return value.to_ascii_lowercase();}
    format!("{:x}",Sha256::digest(id.as_bytes()))[..32].to_owned()
}
struct Prepared{token:String,digest:String,bytes:Arc<[u8]>}
fn placed(data:&[u8],links:&BTreeMap<String,Embedded<'_>>,b:&mut Budget<'_>,cache:&mut BTreeMap<String,Prepared>)->Option<Arc<str>>{
    if data.len().saturating_mul(12)>b.free{return None;}
    let fields=block(data)?;
    if fields.contains_key("filterFX"){return None;}
    let identifier=descriptor::get(&fields,"Idnt")?;
    let src=links.get(identifier)?;
    let dimensions=dimensions(&fields,src)?;
    if !geometry::plain_warp(&fields,dimensions){return None;}
    let transform=fields.get("nonAffineTransform").or_else(||fields.get("Trnf"))?;
    let matrix=geometry::placement(dimensions,transform)?;
    let reset=fields.get("mouseDrawReset").and_then(|v|geometry::placement(dimensions,v)).unwrap_or(matrix);
    let variant=fields.get("comp").or_else(||fields.get("compInfo").and_then(object)?.get("compID"))
        .and_then(numeric).filter(|n|*n>=0.&&n.fract()==0.&&*n<=i32::MAX as f64).map(|n|n as i32);
    let levels=fields.get("mouseDrawSourceDepth").and_then(numeric).filter(|n|*n>=1.&&*n<=MAX_NEST as f64).map_or(1,|n|n as u8);
    let id=normalize(identifier);
    let (format,_)=format(src.payload)?;
    if !cache.contains_key(&id){
        b.claim(src.payload.len()+1024).ok()?;
        let digest=sha(src.payload,b.ctx).ok()?;
        cache.insert(id.clone(),Prepared{token:identifier.to_owned(),digest,bytes:Arc::from(src.payload)});
    }
    let ready=cache.get(&id)?;
    if ready.token!=identifier{return None;}
    let value=json!({"id":id,"name":src.name,"format":format,"dimensions":dimensions,"digest":ready.digest,
        "linked":false,"matrix":matrix,"reset":reset,"levels":levels,"variant":variant});
    Some(value.to_string().into())
}
pub(crate) fn restore(doc:&mut Document,b:&mut Budget<'_>)->Res<()>{
    let labels=extra::keys(doc.metadata.get(extra::TAGS));
    let native=labels.iter().filter(|key|matches!(extra::tag(key).as_ref(),Some(b"lnkD"|b"lnk2"|b"lnk3"))).collect::<BTreeSet<_>>();
    if native.is_empty(){
        if doc.layers.iter().filter_map(metadata).flatten().any(|key|
            matches!(extra::tag(&key).as_ref(),Some(b"SoLd"|b"PlLd"|b"plLd"|b"SoLE"))){
            b.preserve(FALLBACK);
        }
        return Ok(());
    }
    let mut sources=BTreeMap::new();
    for &key in &native{
        let data=doc.assets.get(key).ok_or(BAD)?;
        if links(data,&mut sources).is_none(){b.preserve(FALLBACK);return Ok(());}
    }
    let mut ready=BTreeMap::new();
    let mut partial=false;
    let start=b.free;
    let mut changes=vec![];
    let mut obsolete=Vec::new();
    for (index,layer) in doc.layers.iter().enumerate(){
        let Some(mut keys)=metadata(layer)else{continue;};
        let Some(key)=keys.iter().find(|v|extra::tag(v)==Some(*b"SoLd"))else{
            partial|=keys.iter().any(|s|matches!(extra::tag(s).as_ref(),Some(b"PlLd"|b"plLd"|b"SoLE")));
            continue;
        };
        b.ctx.checkpoint()?;
        let raw=doc.assets.get(key).ok_or(BAD)?;
        if layer.group||effect::text(layer)||effect::adjustment(layer){partial=true;continue;}
        let Some(info)=placed(raw,&sources,b,&mut ready)else{partial=true;continue;};
        b.claim(info.len()+128)?;
        keys.retain(|k|{
            if matches!(extra::tag(k).as_ref(),Some(b"SoLd"|b"PlLd"|b"plLd")){
                obsolete.push(k.clone());false
            }else{true}
        });
        let tags=if keys.is_empty(){None}
        else if let Some(old)=layer.metadata.get(extra::TAGS){
            let mut v:Value=serde_json::from_str(old).map_err(|_|BAD)?;
            v["keys"]=json!(keys);
            let data=v.to_string();
            b.claim(data.len())?;
            Some(Arc::<str>::from(data))
        }else{return Err(BAD.into());};
        changes.push((index,info,tags));
    }
    drop(sources);
    b.ctx.checkpoint()?;
    // One payload may back several instances. Avoid forking the shared
    // original if one of those instances uses an unsupported warp or filter.
    if partial||changes.is_empty(){
        b.free=start;b.preserve(FALLBACK);
        return Ok(());
    }
    let keys=labels.iter().filter(|k|!native.contains(*k)).collect::<Vec<_>>();
    if keys.is_empty(){doc.metadata.remove(extra::TAGS);}
    else{doc.metadata.insert(extra::TAGS.into(),json!(keys).to_string().into());}
    obsolete.extend(native.into_iter().cloned());
    for (index,info,tags) in changes{
        let layer=&mut doc.layers[index];
        layer.metadata.insert(effect::SMART.into(),info);
        if let Some(data)=tags{layer.metadata.insert(extra::TAGS.into(),data);}
        else{layer.metadata.remove(extra::TAGS);}
    }
    for key in obsolete{
        if let Some(data)=doc.assets.remove(&key){b.free=b.free.saturating_add(data.len());}
    }
    for (id,link) in ready{
        doc.assets.insert(format!("{PREFIX}{id}"),link.bytes);
    }
    Ok(())
}
