//! shmd/cmls layers store their appearance at each captured state.
use super::*;
use serde_json::Value;
use tileset::Pool;
const LOSS:&str="图层复合的部分效果仅能由 MouseDraw 读取";
const SHAPE:&str="mouseDrawAppearance";

pub(crate) fn encode(style:&Value,base:Field,plan:&mut Plan,b:&mut Budget<'_>)->Res<Fields>{
    let style=Style::read(style.clone())?;
    let model=surface::settings(&style,&mut plan.light);
    let fx=effect::encode(&model,&mut plan.pool,b);
    let custom=fx.is_err();
    if custom{b.ctx.checkpoint()?;b.warn(LOSS);}
    let mut controls=options::encode(&style,ONE,ONE,Blend::Normal);
    let Field::Object(_,extra)=base else{return Err(BAD.into())};
    let Field::Object(_,options)=&mut controls else{return Err(BAD.into())};
    for (k,v) in extra{
        if matches!(k.as_str(),"Md  "|"Opct"|"fillOpacity"){options.insert(k,v);}
    }
    let mut fields=Fields::from([
        ("Lefx".into(),Field::Object("Lefx".into(),fx.unwrap_or_default())),
        ("blendOptions".into(),controls),
    ]);
    let extension=surface::extension(&mut fields,&style,custom,&plan.pool,b)?;
    fields.insert(SHAPE.into(),Field::Data(extension));
    Ok(fields)
}
pub(crate) fn clear()->Field{
    Field::Object("Lefx".into(),Fields::from([
        ("masterFXSwitch".into(),Field::Bool(false)),("Scl ".into(),percent(1.)),
    ]))
}
pub(crate) enum Capture{Unchanged,Clear,Set(Value)}
pub(crate) fn decode(state:&Fields,pool:&Pool,b:&mut Budget<'_>)->Res<Capture>{
    let Some(native)=object(state,"Lefx")else{return Ok(Capture::Unchanged)};
    let mut style=effect::decode(native,pool,b)?;
    if let Some(fields)=object(state,"blendOptions"){options::decode(fields,&mut style)?;}
    if let Some(Field::Data(extension))=state.get(SHAPE){
        let fields=state.iter().filter(|(k,_)|matches!(k.as_str(),"Lefx"|"blendOptions"))
            .map(|(k,v)|(k.clone(),v.clone())).collect();
        match surface::restore(extension,&fields,&style,pool,b){
            Ok(v)=>style=v,Err(_)=>b.preserve("图层复合的附加样式已过期，改用 Photoshop 标准效果"),
        }
    }
    if style.items.is_empty()&&!style.enabled&&object(state,"mouseDrawProperties").is_some_and(|v|flag(v,"clearStyle",false)){
        return Ok(Capture::Clear);
    }
    style.validate()?;
    let value=serde_json::to_value(style).map_err(|_|BAD)?;
    if value.to_string().len()>1<<20{return Err(LIMIT.into());}
    Ok(Capture::Set(value))
}
