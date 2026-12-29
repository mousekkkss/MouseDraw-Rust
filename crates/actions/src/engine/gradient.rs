//! A recorded fill is self-contained. An imported action must never
//! resolve an integer attachment in the destination project.
use mousedraw_canvas::Document;
use mousedraw_edits::{Work,gradient::{self,Recipe}};
use serde_json::Value;
pub(super) fn replay(doc:&mut Document,op:&Value,w:&mut Work<'_>)->Result<(),String>{
    let payload=op.get("recipe").ok_or("缺少渐变参数")?;
    if payload.pointer("/spec/fill/tile/attachment").is_some_and(|v|!v.is_null()){
        return Err("动作不能引用其他工程的图案附件，请重新录制".into());
    }
    let mut recipe:Recipe=serde_json::from_value(payload.clone()).map_err(|_|"渐变动作参数损坏")?;
    recipe.spec.validate()?;
    if let Some(raw)=op.get("size"){
        let [x,y]:[u32;2]=serde_json::from_value(raw.clone()).map_err(|_|"渐变动作画布尺寸无效")?;
        if x==0||y==0||x.max(y)>131072{return Err("渐变动作范围无效".into());}
        if [x,y]!=doc.dimensions(){
            recipe.spec.project([doc.width as f64/x as f64,0.,0.,0.,doc.height as f64/y as f64,0.,0.,0.,1.])?;
        }
    }
    gradient::apply(doc,&recipe,None,w)
}
#[cfg(test)]
mod tests{
    use super::*;
    use mousedraw_canvas::Depth;
    use mousedraw_workset::Context;
    #[test]
    fn rejects_imported_references_before_modifying_a_layer(){
        let mut d=Document::new(2,2,Depth::Sixteen).unwrap();
        let ctx=Context::standalone();
        let op=serde_json::json!({"recipe":{"spec":{"fill":{"tile":{"attachment":0}}}}});
        assert!(replay(&mut d,&op,&mut Work::new(&ctx,1<<20)).unwrap_err().contains("附件"));
        assert_eq!(d.layers.len(),1);
    }
}
