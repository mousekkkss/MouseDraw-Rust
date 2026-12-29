//! Layer effects (lfx2/lmfx/lfxs), blend ranges and channel restrictions.
use super::*;
use fx::{Band,Gate,Knockout};
use tileset::Pool;
use sha2::{Digest,Sha256};

const INVALID:&str="Photoshop 样式参数不完整";
const PRIVATE:&str="部分样式没有对应的 Photoshop 效果，完整外观见兼容合成图，原始样式保留在 MouseDraw 扩展中";
const PARTIAL:&str="部分样式的高精度扩展未能写入，已保留可用的 Photoshop 选项，请保存 MDS 正本";
const STALE:&str="图层样式的扩展设置已变化或损坏，将使用 Photoshop 原生效果";
const FX:[[u8;4];3]=[*b"lfxs",*b"lmfx",*b"lfx2"];
const CAP:usize=8<<20;
pub(super) fn key(k:&[u8;4])->bool{
    matches!(k,b"lfx2"|b"lmfx"|b"lfxs"|b"lrFX"|b"brst"|b"clbl"|b"infx"|b"knko"|b"lmgm"|b"vmgm"|b"tsly"|b"mDsx")
}
fn switches(style:&Style)->Vec<extra::Block>{
    let mut result=Vec::new();
    let disabled:Vec<_>=style.channels.iter().enumerate().filter(|(_,active)|!**active)
        .flat_map(|(i,_)|(i as i32).to_be_bytes()).collect();
    if !disabled.is_empty(){result.push((*b"brst",disabled));}
    let depth=match style.knockout{Knockout::None=>0u8,Knockout::Shallow=>1,Knockout::Deep=>2};
    if depth!=0{result.push((*b"knko",vec![depth,0,0,0]));}
    for (tag,value,default) in [
        (*b"clbl",style.clipped_as_group,true),(*b"infx",style.interior_as_group,false),
        (*b"lmgm",style.mask_hides_effects,false),(*b"vmgm",style.vector_hides_effects,false),
        (*b"tsly",style.transparency_shapes,true),
    ]{
        if value!=default{result.push((tag,vec![u8::from(value),0,0,0]));}
    }
    result
}
pub(super) fn ranges(style:&Style)->Vec<u8>{
    if !style.blend_if.values().any(Gate::active){return Vec::new();}
    let mut bytes=Vec::with_capacity(40);
    for kind in Band::ALL{
        let gate=style.blend_if.get(kind).copied().unwrap_or_default();
        bytes.extend(gate.source);bytes.extend(gate.under);
    }
    bytes.extend(fx::OPEN);bytes.extend(fx::OPEN);
    bytes
}
fn unpack(style:&mut Style,records:&Blocks,ranges:&[u8])->Res<()>{
    for (band,row) in Band::ALL.iter().zip(ranges.chunks_exact(8)){
        let source=row[..4].try_into().map_err(|_|INVALID)?;
        let under=row[4..].try_into().map_err(|_|INVALID)?;
        style.blend_if.insert(*band,Gate{source,under});
    }
    if let Some(raw)=records.get(b"brst"){
        if !raw.len().is_multiple_of(4){return Err(INVALID.into());}
        for chunk in raw.chunks_exact(4){
            let channel=u32::from_be_bytes(chunk.try_into().map_err(|_|INVALID)?)as usize;
            if let Some(v)=style.channels.get_mut(channel){*v=false;}
        }
    }
    let switch=|k:&[u8;4],default:u8|records.get(k).and_then(|s|s.first()).copied().unwrap_or(default);
    style.knockout=match switch(b"knko",0){0=>Knockout::None,2=>Knockout::Deep,_=>Knockout::Shallow};
    style.clipped_as_group=switch(b"clbl",1)!=0;
    style.interior_as_group=switch(b"infx",0)!=0;
    style.mask_hides_effects=switch(b"lmgm",0)!=0;
    style.vector_hides_effects=switch(b"vmgm",0)!=0;
    style.transparency_shapes=switch(b"tsly",1)!=0;
    style.validate()?;
    Ok(())
}
fn dictionary(fx:Fields,model:&Style,light:Option<[i32;2]>)->Fields{
    let mut fields=Fields::from([
        ("Lefx".into(),Field::Object("Lefx".into(),fx)),
        ("blendOptions".into(),options::encode(model,ONE,ONE,Blend::Normal)),
    ]);
    if let Some([angle,altitude])=light{
        fields.insert("globalAngle".into(),Field::Int(angle));
        fields.insert("globalAltitude".into(),Field::Int(altitude));
    }
    fields
}
pub(super) fn settings(model:&Style,light:&mut Option<[i32;2]>)->Style{
    let mut spec=model.clone();
    if model.items.iter().any(|s|s.global){
        let source=[model.angle.round()as i32,model.altitude.round()as i32];
        let shared=*light.get_or_insert(source);
        if shared!=source{
            for s in spec.items.iter_mut().filter(|s|s.global){
                s.angle=model.angle;s.altitude=model.altitude;s.global=false;
            }
        }
    }
    spec
}
fn private_fallback(style:&Style,controls:&Fields,b:&Budget<'_>)->Res<Vec<u8>>{
    let mut saved=style.clone();
    exact::clean(&mut saved)?;
    let mut raw=vec![0;32];
    serde_json::to_writer(&mut raw,&saved).map_err(|_|INVALID)?;
    if raw.len()>CAP||raw.len()>b.free/4{return Err(LIMIT.into());}
    let digest=signature(controls,&raw[32..]);
    raw[..32].copy_from_slice(&digest);
    Ok(raw)
}
fn signature(f:&Fields,bytes:&[u8])->[u8;32]{
    let mut native=Vec::new();
    descriptor::write(&mut native,"Styl",f);
    let mut hash=Sha256::new();hash.update(b"MDX2");hash.update(native);hash.update(bytes);hash.finalize().into()
}
pub(super) fn encode(style:&Style,group:bool,plan:&mut Plan,row:&mut Row,b:&mut Budget<'_>)->Res<()>{
    style.validate()?;
    let spec=settings(style,&mut plan.light);
    let mut rows=switches(style);
    let fx=effect::encode(&spec,&mut plan.pool,b);
    let custom=fx.is_err();
    if custom{b.ctx.checkpoint()?;}
    let fx=fx.unwrap_or_default();
    if !custom{
        let key=if group{*b"lfxs"}else if effect::multi(&fx){*b"lmfx"}else{*b"lfx2"};
        let mut raw=vec![0;4];descriptor::write(&mut raw,"null",&fx);
        raw.resize(raw.len().next_multiple_of(4),0);
        if raw.len()>CAP{return Err(LIMIT.into());}
        rows.push((key,raw));
    }
    let uses_global=!custom&&spec.items.iter().any(|s|s.global);
    let mut fields=dictionary(fx,style,if uses_global{plan.light}else{None});
    match extension(&mut fields,style,custom,&plan.pool,b){
        Ok(block)=>{
            if custom{b.warn(PRIVATE);}
            rows.push((*b"mDsx",block));
        }
        Err(_)=>{b.ctx.checkpoint()?;b.warn(PARTIAL);}
    }
    row.ranges=ranges(style);
    row.blocks.extend(rows);
    Ok(())
}
pub(super) fn extension(fields:&mut Fields,style:&Style,custom:bool,pool:&Pool,b:&Budget<'_>)->Res<Vec<u8>>{
    let data=if custom{
        private_fallback(style,fields,b)?
    }else{
        exact::bind(fields,style,pool,b)?;
        let Some(Field::Data(data))=fields.remove(exact::KEY)else{return Err(INVALID.into())};
        data
    };
    let mut block=if custom{b"MDX2".to_vec()}else{b"MDX1".to_vec()};
    block.extend_from_slice(&(data.len()as u32).to_be_bytes());block.extend(data);
    Ok(block)
}
pub(super) fn restore(raw:&[u8],native:&Fields,parsed:&Style,pool:&Pool,b:&mut Budget<'_>)->Res<Style>{
    if raw.len()<41||raw.len()>CAP+9{return Err(STALE.into());}
    let len=u32::from_be_bytes(raw[4..8].try_into().map_err(|_|STALE)?)as usize;
    if !(33..=CAP).contains(&len)||len>b.free/8{return Err(STALE.into());}
    let bytes=raw.get(8..8+len).ok_or(STALE)?;
    if raw.starts_with(b"MDX1"){return exact::read(bytes,native,parsed,pool,b);}
    if !raw.starts_with(b"MDX2")||bytes[..32]!=signature(native,&bytes[32..]){return Err(STALE.into());}
    let mut model=Style::parse(&bytes[32..])?;
    exact::clean(&mut model)?;
    Ok(model)
}
pub(super) fn decode(records:&Blocks,ranges:&[u8],light:Option<[i32;2]>,pool:&Pool,b:&mut Budget<'_>)->Res<Option<Style>>{
    let raw=FX.iter().find_map(|key|records.get(key));
    let mut effects=Fields::new();
    let mut style=if let Some(raw)=raw{
        if raw.len()>CAP||raw.len()>b.free/12||!raw.starts_with(&[0;4]){return Err(INVALID.into());}
        let (_,f)=descriptor::Reader::presets(&raw[4..]).descriptor().ok_or(INVALID)?;
        effects=f;
        effect::decode(&effects,pool,b)?
    }else if let Some(data)=records.get(b"lrFX"){
        legacy::parse(data,b)?
    }else{Style::default()};
    let uses_global=style.items.iter().any(|s|s.global);
    if let Some([angle,altitude])=light&&uses_global{
        style.angle=f64::from(angle).clamp(-360.,360.);
        style.altitude=f64::from(altitude).clamp(0.,90.);
    }
    unpack(&mut style,records,ranges)?;
    if let Some(data)=records.get(b"mDsx"){
        let native=dictionary(effects,&style,if uses_global{light}else{None});
        match restore(data,&native,&style,pool,b){
            Ok(model)=>return Ok(Some(model)),
            Err(_)=>b.preserve(STALE),
        }
    }
    let present=raw.is_some()||records.contains_key(b"lrFX")||style!=Style::default();
    Ok(present.then_some(style))
}
