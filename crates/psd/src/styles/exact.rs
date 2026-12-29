//! Preserve editable control curves and the user's cross-effect order.
//! Photoshop controls win if a preset, its effects, or a referenced
//! pattern has changed. Native pattern pixels are never duplicated here.
use super::*;
use sha2::{Digest,Sha256};
use tileset::Pool;
pub(crate) const KEY:&str="mouseDrawEffects";
const ERROR:&str="扩展样式数据不完整或已过期，将使用原生 Photoshop 参数";
const CAP:usize=2<<20;
fn patterns(hash:&mut Sha256,field:&Field,pool:&Pool)->Res<()>{
    match field{
        Field::Object(_,m)=>{
            if let Some(tile)=object(m,"Ptrn"){
                hash.update(pool.signature(get(tile,"Idnt").ok_or(ERROR)?).ok_or(ERROR)?);
            }
            for x in m.values(){patterns(hash,x,pool)?;}
        }
        Field::List(v)=>for x in v{patterns(hash,x,pool)?;},
        _=>{}
    }
    Ok(())
}
fn digest(native:&Fields,pool:&Pool,data:&[u8])->Res<[u8;32]>{
    let mut bytes=Vec::new();
    descriptor::write(&mut bytes,"Styl",native);
    let mut h=Sha256::new();
    h.update(b"MDE1");h.update((bytes.len()as u64).to_be_bytes());h.update(bytes);
    for field in native.values(){patterns(&mut h,field,pool)?;}
    h.update(data);
    Ok(h.finalize().into())
}
pub(super) fn clean(style:&mut Style)->Res<()>{
    style.extra.clear();
    for step in &mut style.items{
        step.extra.clear();
        if let Some(value)=&step.ramp{
            let mut model=serde_json::from_value::<fill::Ramp>((**value).clone()).map_err(|_|ERROR)?;
            model.validate()?;
            step.ramp=Some(Arc::new(serde_json::to_value(model).map_err(|_|ERROR)?));
        }
    }
    style.validate()?;
    Ok(())
}
pub(crate) fn bind(native:&mut Fields,style:&Style,pool:&Pool,b:&Budget<'_>)->Res<()>{
    let mut source=style.clone();
    clean(&mut source)?;
    let mut indices=0u32;
    for (i,step) in source.items.iter_mut().enumerate(){
        if step.swatch.take().is_some()&&matches!(step.kind,Kind::Bevel|Kind::PatternOverlay|Kind::Stroke){
            indices|=1<<i;
        }
    }
    let mut bytes=vec![0u8;32];
    bytes.extend_from_slice(&indices.to_be_bytes());
    serde_json::to_writer(&mut bytes,&source).map_err(|_|ERROR)?;
    if bytes.len()>CAP||bytes.len()>b.free/8{return Err(LIMIT.into());}
    let signature=digest(native,pool,&bytes[32..])?;
    bytes[..32].copy_from_slice(&signature);
    native.insert(KEY.into(),Field::Data(bytes));
    Ok(())
}
pub(crate) fn read(bytes:&[u8],native:&Fields,parsed:&Style,pool:&Pool,b:&mut Budget<'_>)->Res<Style>{
    if bytes.len()<37||bytes.len()>CAP||bytes.len()>b.free/8||bytes[..32]!=digest(native,pool,&bytes[32..])?{
        return Err(ERROR.into());
    }
    let indices=u32::from_be_bytes(bytes[32..36].try_into().map_err(|_|ERROR)?);
    let mut style=Style::parse(&bytes[36..])?;
    if style.items.len()!=parsed.items.len(){return Err(ERROR.into());}
    let mut kinds=std::collections::BTreeMap::<Kind,usize>::new();
    for (i,step) in style.items.iter_mut().enumerate(){
        if step.swatch.is_some(){return Err(ERROR.into());}
        let n=kinds.entry(step.kind).or_default();
        let actual=parsed.items.iter().filter(|v|v.kind==step.kind).nth(*n).ok_or(ERROR)?;
        if indices&(1<<i)!=0{step.swatch=actual.swatch.clone();}
        *n+=1;
    }
    clean(&mut style)?;
    Ok(style)
}
pub(crate) fn resolve(native:&mut Fields,base:Style,pool:&Pool,b:&mut Budget<'_>)->Style{
    if let Some(Field::Data(extension))=native.remove(KEY){
        match read(&extension,native,&base,pool,b){
            Ok(style)=>return style,Err(_)=>b.warn(ERROR),
        }
    }
    base
}
