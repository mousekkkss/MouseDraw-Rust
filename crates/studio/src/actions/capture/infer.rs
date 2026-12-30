use super::*;
use mousedraw_canvas::Layer;
use serde_json::Map;

pub(super) fn selection(d:&Desk,code:u16,ids:&[u64])->Option<Step>{
    let doc=d.editor.doc();
    let id=match code{
        125=>"linked",130=>if doc.edit_mask{"useMask"}else{"useLayer"},
        157=>"higher",158=>"lower",161=>"top",162=>"bottom",180=>"allLayers",_=>"",
    };
    if !id.is_empty(){return Some(Step::command(d.shortcuts.title(code),id));}
    let mut names=Vec::with_capacity(ids.len());
    for &id in ids.iter().filter(|&&id|id!=doc.active).chain(std::iter::once(&doc.active)){
        let row=doc.layer(id)?;
        if row.group!=doc.active_layer().group{return None;}
        names.push(&row.name);
    }
    Some(Step::new("选择图层",json!({"kind":"choose","names":names,"mask":doc.edit_mask,"group":doc.active_layer().group})))
}
fn properties(old:&Layer,l:&Layer)->Map<String,Value>{
    let mut patch=Map::new();
    macro_rules! field {
        ($key:literal,$name:ident,$value:expr)=>{
            if old.$name!=l.$name{patch.insert($key.into(),json!($value));}
        }
    }
    field!("name",name,l.name);
    field!("visible",visible,l.visible);
    field!("opacity",opacity,f64::from(l.opacity)/65535.);
    field!("fillOpacity",fill_opacity,f64::from(l.fill_opacity)/65535.);
    field!("maskDensity",mask_density,f64::from(l.mask_density)/65535.);
    if l.mask.is_some()&&old.mask_feather()!=l.mask_feather(){
        patch.insert("maskFeather".into(),json!(l.mask_feather()));
    }
    field!("alphaLock",alpha_lock,l.alpha_lock);
    field!("pixelLock",lock_pixels,l.lock_pixels);
    field!("positionLock",lock_position,l.lock_position);
    field!("locked",locked,l.locked);
    field!("clip",clip,l.clip);
    field!("maskEnabled",mask_enabled,l.mask_enabled);
    field!("maskLinked",mask_linked,l.mask_linked);
    field!("collapsed",expanded,!l.expanded);
    field!("tag",tag,l.tag);
    if l.blend!=old.blend||l.passthrough!=old.passthrough{
        patch.insert("blend".into(),json!(if l.group&&l.passthrough{"pass"}else{l.blend.code()}));
    }
    patch
}
fn simple(code:u16,before:&Document,doc:&Document)->Option<&'static str>{
    Some(match code{
        29=>"cut",32|33=>"paste",34=>"pasteInside",35=>"pasteOutside",
        36 if doc.layers.len()<before.layers.len()=>"remove",36=>"clear",37=>"clearOutside",
        38=>"foreground",39=>"background",
        70=>"cropSelection",71=>"flipX",72=>"left",73=>"right",
        113 if before.selection.is_none()=>"duplicate",113=>"viaCopy",114=>"viaCut",115=>"duplicate",
        116=>"clearLayer",117=>"remove",119=>"mergeStack",120=>"releaseStack",122=>"ungroup",
        123 if doc.active_layer().clip=>"clip",123=>"release",124=>"link",129=>"maskAdd",133=>"maskHide",
        153=>"front",154=>"moveUp",155=>"moveDown",156=>"back",
        163=>"merge",164=>"mergeVisible",165=>"stamp",166=>"stampSelected",167=>"flatten",
        176=>"all",177=>"none",178=>"reselect",179=>"inverse",
        _=>return None
    })
}
pub(super) fn step(d:&Desk,code:u16,before:&Document,label:&str)->Option<Step>{
    let doc=d.editor.doc();
    let active=doc.active_layer();
    if let Some(id)=simple(code,before,doc){return Some(Step::command(label,id));}
    let op=match code{
        40|41=>{
            let color=if code==40{colors(d).fg}else{colors(d).bg};
            let [r,g,b,_]=mousedraw_canvas::rgba8(color);
            json!({"kind":"fill","preserve":true,"blend":"source-over","opacity":1,"rgba16":color,"color":format!("#{r:02x}{g:02x}{b:02x}")})
        }
        56|57=>json!({"kind":"transform","method":"pixel","params":{"sx":if code==56{-1}else{1},"sy":if code==57{-1}else{1},"angle":0,"shear":0,"x":0,"y":0}}),
        58|59=>json!({"kind":"depth","bits":if code==58{8}else{16}}),
        74..=77=>json!({"kind":"auto","id":(["tone","contrast","color","desaturate"][(code-74)as usize])}),
        121=>json!({"kind":"group","name":active.name}),
        190=>json!({"kind":"selection","source":"layer","mode":"replace"}),
        192..=195=>json!({"kind":"selection","source":"component","component":i32::from(code)-193,"mode":"replace"}),
        _=>{
            if doc.layers.len()==before.layers.len()+1&&before.layer(doc.active).is_none(){
                if active.group{return Some(Step::new(label,json!({"kind":"group","name":active.name})));}
                let old=before.active_layer();
                if old.pixels.same(&active.pixels)&&!old.pixels.is_empty(){return Some(Step::command(label,"duplicate"));}
                if !active.pixels.is_empty()||!active.metadata.is_empty(){return None;}
                let patch=properties(&Layer::empty(0,""),active);
                json!({"kind":"new","patch":patch,"below":code==111,"mask":active.mask.is_some()})
            }else if doc.layers.len()+1==before.layers.len()&&doc.layer(before.active).is_none(){
                return Some(Step::command(label,"remove"));
            }else if doc.selection.is_none()&&before.selection.is_some()&&before.dimensions()==doc.dimensions(){
                return Some(Step::command(label,"none"));
            }else{
                let prior=before.layer(active.id)?;
                if active.mask.is_some()&&prior.mask.is_none(){
                    return Some(Step::command(label,if active.mask_default==0&&before.selection.is_none(){"maskHide"}else{"maskAdd"}));
                }
                if active.mask.is_none()&&prior.mask.is_some(){
                    return Some(Step::command(label,if active.pixels.same(&prior.pixels){"maskDelete"}else{"maskApply"}));
                }
                let patch=properties(prior,active);
                if patch.is_empty(){return None;}
                json!({"kind":"layer","patch":patch})
            }
        }
    };
    Some(Step::new(label,op))
}
