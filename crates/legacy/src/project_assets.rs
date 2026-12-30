//! Project the known attachment references into a separate MDS 1
//! snapshot. The original document, other revisions and live shared sources
//! keep their original attachment identifiers throughout the operation.
use super::*;
use mousedraw_workset::Context;

/// Enumerate attachment slots by schema. Image planes and identifiers with
/// unrelated meanings must never be renumbered by a generic JSON traversal.
pub(crate) fn references(root:&mut Value,mut apply:impl FnMut(&mut Value)->Result<()>)->Result<()>{
    let mut slot=|row:&mut Value,path:&str|->Result<()>{
        if let Some(value)=row.pointer_mut(path).filter(|v|!v.is_null()){apply(value)?;}
        Ok(())
    };
    slot(root,"/cropSource/data")?;
    for layer in root.get_mut("layers").and_then(Value::as_array_mut).ok_or(INVALID)?{
        for path in ["/smart/attachment","/smart/develop/attachment","/gradient/fill/tile/attachment"]{
            slot(layer,path)?;
        }
    }
    for path in ["/extra/colorManagement/assigned","/extra/colorManagement/proof/target"]{
        if let Some(profile)=root.pointer_mut(path)&&profile["id"]=="icc"{slot(profile,"/attachment")?;}
    }
    if let Some(photos)=root.pointer_mut("/referenceBoard/photos").and_then(Value::as_array_mut){
        for photo in photos{slot(photo,"/data")?;slot(photo,"/thumb")?;}
    }
    if let Some(nai)=root.pointer_mut("/extra/nai").filter(|v|!v.is_null()){
        slot(nai,"/source")?;
        slot(nai,"/matte")?;
        for frame in nai.get_mut("boxes").and_then(Value::as_array_mut).ok_or(INVALID)?{
            for path in ["/link/data","/link/paint/data","/mask/data","/displayMask/data","/lockArea/data","/lockImage/data"]{
                slot(frame,path)?;
            }
            for item in frame.get_mut("candidates").and_then(Value::as_array_mut).ok_or(INVALID)?{
                slot(item,"/data")?;
            }
        }
    }
    if let Some(margins)=root.get_mut("margins").and_then(Value::as_object_mut){
        for areas in margins.values_mut(){
            for area in areas.as_array_mut().ok_or(INVALID)?{slot(area,"/attachment")?;}
        }
    }
    Ok(())
}

pub(crate) fn project<'a>(
    root:&mut Value,doc:&'a Document,lengths:Vec<Vec<usize>>,profiles:profiles::Projection<'a>,
    limit:usize,ctx:&Context,
)->Result<Vec<(&'a [u8],Vec<usize>)>>{
    let tracked=archive::index(doc)?;
    let start=lengths.len();
    let mut live=vec![false;start+profiles.extra.len()];
    references(root,|v|{
        *live.get_mut(count(v)?).ok_or(MISSING)?=true;
        Ok(())
    })?;
    let mut map=vec![None;live.len()];
    let mut parts=Vec::with_capacity(live.len());
    let mut total=0usize;
    let mut verify=0u64;
    for (i,sizes) in lengths.into_iter().enumerate(){
        ctx.checkpoint()?;
        let bytes=doc.assets.get(&key(i)).ok_or(MISSING)?.as_ref();
        // A released candidate leaves an empty, unreferenced slot so
        // that unrelated attachments keep their stable indices in MDS 2.
        if sizes.is_empty()&&bytes.is_empty(){
            if live[i]||tracked.contains_key(&i){return Err(MISSING.into());}
            continue;
        }
        if !live[i]{
            // Only superseded, validated profiles or confirmed pattern
            // origins can be omitted. Unknown attachments remain an error.
            if profiles.original.contains(&i)&&!tracked.contains_key(&i){continue;}
            let size=*tracked.get(&i).ok_or(MISSING)?;
            verify=verify.saturating_add(size.bytes()as u64);
            if verify>(limit as u64).saturating_mul(16).min(4u64<<30){return Err(BUDGET.into());}
            nested(Kind::Pattern(size),bytes,512<<10,ctx)?;
            continue;
        }
        total=total.checked_add(bytes.len()).ok_or(RANGE)?;
        if total>ASSET_LIMIT{return Err(RANGE.into());}
        map[i]=Some(parts.len());
        parts.push((bytes,sizes));
    }
    for (offset,bytes) in profiles.extra.into_iter().enumerate() {
        ctx.checkpoint()?;
        let i=start+offset;
        if !live[i] {return Err(MISSING.into());}
        total=total.checked_add(bytes.len()).ok_or(RANGE)?;
        if total>ASSET_LIMIT || parts.len()>=2048 {return Err(RANGE.into());}
        map[i]=Some(parts.len());
        // A one-byte tail is not a valid legacy block. Split into
        // balanced chunks so even a 256 KiB + 1 ICC is representable.
        let n=bytes.len().div_ceil(256<<10);
        let sizes=(0..n).map(|j|bytes.len()/n+usize::from(j<bytes.len()%n)).collect();
        parts.push((bytes,sizes));
    }
    if parts.len()<map.len(){
        references(root,|v|{
            let next=map.get(count(v)?).copied().flatten().ok_or(MISSING)?;
            *v=Value::from(next);
            Ok(())
        })?;
    }
    Ok(parts)
}
