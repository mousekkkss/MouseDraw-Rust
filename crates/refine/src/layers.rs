use super::*;
use serde::Deserialize;

#[derive(Deserialize)]
struct Label{note:Option<String>}
pub fn candidates(doc:&Document,box_id:&str)->Vec<u64>{
    if !guards::valid_id(box_id){return vec![];}
    let tag=format!("novel:{box_id}");
    doc.layers.iter().filter(|l|!l.group&&l.metadata.get(ROW).is_some_and(|raw|
        raw.len()<=guards::ROOT_LIMIT&&raw.contains("novel")&&
        serde_json::from_str::<Label>(raw).ok().and_then(|v|v.note).as_deref()==Some(tag.as_str())
    )).map(|l|l.id).collect()
}
pub fn select(doc:&mut Document,box_id:&str,layer_id:u64)->Result<()>{
    let candidates=candidates(doc,box_id);
    if !candidates.contains(&layer_id){return Err("候选图层不属于这个区域，或已被删除".into());}
    let targets=candidates.into_iter().collect::<BTreeSet<_>>();
    for layer in &mut doc.layers{
        if targets.contains(&layer.id){layer.visible=layer.id==layer_id;}
    }
    doc.active=layer_id;
    doc.edit_mask=false;
    Ok(())
}
fn set(layer:&mut Layer,kind:&str,box_id:Option<&str>)->Result<()>{
    if layer.group||box_id.is_some_and(|id|!guards::valid_id(id)){return Err(BAD.into());}
    let ctx=Context::standalone();
    let mut work=guards::Work::new(DEFAULT_BUDGET,&ctx)?;
    let mut row=if let Some(raw)=layer.metadata.get(ROW){work.parse(raw,guards::ROOT_LIMIT)?}else{json!({})};
    guards::object(&row)?;
    row["note"]=Value::String(box_id.map_or_else(||kind.into(),|id|format!("{kind}:{id}")));
    let data=serde_json::to_string(&row).map_err(|_|BAD)?;
    if data.len()>guards::ROOT_LIMIT{return Err(BIG.into());}
    layer.metadata.insert(ROW.into(),data.into());
    Ok(())
}
pub fn note(layer:&mut Layer,box_id:Option<&str>)->Result<()>{set(layer,"novel",box_id)}
pub fn note_fit(layer:&mut Layer,id:&str)->Result<()>{set(layer,"nai-fit",Some(id))}
