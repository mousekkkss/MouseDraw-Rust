use super::*;
use std::sync::Arc;
use serde::de::DeserializeOwned;
use mousedraw_canvas::vector_mask;

fn unpack(text:Option<&Arc<str>>)->Result<Value>{
    match text{
        None=>Ok(json!({})),
        Some(raw) if raw.len()>DIRECTORY_LIMIT=>Err(RANGE.into()),
        Some(raw)=>serde_json::from_str::<Value>(raw).ok().filter(Value::is_object).ok_or_else(||INVALID.into()),
    }
}
fn pack(obj:&Value)->Result<Arc<str>>{
    let text=serde_json::to_string(obj).map_err(|_|INVALID)?;
    if text.len()>DIRECTORY_LIMIT{return Err(RANGE.into());}
    Ok(text.into())
}
fn decode<T:DeserializeOwned>(v:&Value)->Result<T>{
    serde_json::from_value(v.clone()).map_err(|_|INVALID.into())
}
fn encode<T:Serialize>(v:&T)->Result<Value>{
    serde_json::to_value(v).map_err(|_|INVALID.into())
}
fn directory(value:&mut Value)->Result<&mut Extras>{
    if value["extra"].is_null(){value["extra"]=json!({});}
    value["extra"].as_object_mut().ok_or_else(||INVALID.into())
}
fn paths(value:&Value)->Result<Option<Paths>>{
    if value.is_null(){return Ok(None);}
    let data:Paths=decode(value)?;
    data.validate()?;
    Ok(Some(data))
}
pub fn book(d:&Document)->Result<Book>{
    let root=unpack(d.metadata.get(ROOT))?;
    let v=&root["extra"]["paths"];
    if v.is_null(){return Ok(Book::default());}
    let book:Book=decode(v)?;
    book.validate()?;Ok(book)
}
pub fn set_book(d:&mut Document,book:&Book)->Result<()>{
    book.validate()?;
    let mut root=unpack(d.metadata.get(ROOT))?;
    directory(&mut root)?.insert("paths".to_owned(),encode(book)?);
    d.metadata.insert(ROOT.into(),pack(&root)?);Ok(())
}
pub fn work_path(d:&Document)->Result<Option<Paths>>{
    paths(&unpack(d.metadata.get(ROOT))?["extra"]["workPath"])
}
pub fn set_work(d:&mut Document,work:Option<&Paths>)->Result<()>{
    let mut root=unpack(d.metadata.get(ROOT))?;
    let extra=directory(&mut root)?;
    if let Some(p)=work{p.validate()?;extra.insert("workPath".into(),encode(p)?);}
    else{extra.remove("workPath");}
    d.metadata.insert(ROOT.into(),pack(&root)?);Ok(())
}
pub fn layer_vector(l:&Layer)->Result<Option<Paths>>{
    paths(&unpack(l.metadata.get(ROW))?["vector"])
}
pub fn put_layer_vector(l:&mut Layer,vector:Option<&Paths>)->Result<()>{
    let mut row=unpack(l.metadata.get(ROW))?;
    if let Some(v)=vector{v.validate()?;row["vector"]=encode(v)?;}
    else{row.as_object_mut().ok_or(INVALID)?.remove("vector");}
    l.metadata.insert(ROW.into(),pack(&row)?);Ok(())
}
#[derive(Clone,Debug,PartialEq)]
pub struct Mask{pub vector:Paths,pub enabled:bool,pub linked:bool,pub density:f64,pub feather:f64}
impl Mask{
    pub fn new(vector:Paths)->Self{Self{vector,enabled:true,linked:true,density:1.,feather:0.}}
    fn check(&self)->Result<()>{
        if !(0.0..=1.).contains(&self.density)||!(0.0..=512.).contains(&self.feather){return Err(INVALID.into());}
        self.vector.validate()
    }
    pub fn rasterize(&self,size:Coord,w:Work<'_>)->Result<Selection>{
        self.check()?;
        let mut out=coverage(&self.vector,size,true,w)?;
        if self.feather>0.{
            out=mask::modify(&out,mask::Modify::Feather,self.feather as f32,false,mask::Corner::Sharp,w.reserve(out.bytes())?)?;
        }
        if self.density<1.{
            let density=clamp16(self.density*65535.);
            out=mask::remap(&out,|a|!mul(!a,density),w.reserve(out.bytes())?)?;
        }
        Ok(out)
    }
}
fn read_mask(row:&Value)->Result<Option<Mask>>{
    let Some(vector)=paths(&row["vectorMask"])? else{return Ok(None);};
    let v=Mask{vector,enabled:row["vectorMaskEnabled"]!=false,linked:row["vectorMaskLinked"]!=false,
        density:row["vectorMaskDensity"].as_f64().unwrap_or(1.),
        feather:row["vectorMaskFeather"].as_f64().unwrap_or(0.)};
    v.check()?;Ok(Some(v))
}
pub fn layer_mask(l:&Layer)->Result<Option<Mask>>{
    read_mask(&unpack(l.metadata.get(ROW))?)
}
fn cache(doc:&mut Document,id:u64,item:Option<&Mask>,w:Work<'_>)->Result<usize>{
    w.check()?;
    let pixels=item.filter(|v|v.enabled).map(|v|v.rasterize(doc.dimensions(),w)).transpose()?;
    let bytes=pixels.as_ref().map_or(0,|p|p.iter().count()*tiles::BYTES);
    w.reserve(bytes+pixels.as_ref().map_or(0,Selection::bytes))?;
    vector_mask::set(doc,id,pixels.as_ref())?;
    Ok(bytes)
}
pub fn set_mask(doc:&mut Document,id:u64,item:Option<&Mask>,w:Work<'_>)->Result<()>{
    let mut row=unpack(doc.layer(id).ok_or(INVALID)?.metadata.get(ROW))?;
    if let Some(m)=item{
        m.check()?;
        row["vectorMask"]=encode(&m.vector)?;
        row["vectorMaskEnabled"]=json!(m.enabled);row["vectorMaskLinked"]=json!(m.linked);
        row["vectorMaskDensity"]=json!(m.density);row["vectorMaskFeather"]=json!(m.feather);
    }else{
        let record=row.as_object_mut().ok_or(INVALID)?;
        for key in ["vectorMask","vectorMaskEnabled","vectorMaskLinked","vectorMaskDensity","vectorMaskFeather"]{
            record.remove(key);
        }
    }
    let text=pack(&row)?;
    cache(doc,id,item,w)?;
    doc.layer_mut(id).ok_or(INVALID)?.metadata.insert(ROW.into(),text);
    Ok(())
}
/// Rebuild derived planes after reading a compatibility document. Nothing is
/// installed in the caller's document until every mask has succeeded.
pub fn rebuild_masks(doc:&mut Document,ctx:&Context,budget:usize)->Result<()>{
    let mut w=Work::new(ctx,budget);
    let mut staged=None;
    for l in &doc.layers{
        w.check()?;
        let has_cache=vector_mask::get(doc,l.id).is_some();
        if !has_cache&&!l.metadata.get(ROW).is_some_and(|s|s.contains("vectorMask")){continue;}
        let m=layer_mask(l)?;
        if m.is_none()&&!has_cache{continue;}
        let target=staged.get_or_insert_with(||doc.clone());
        let bytes=cache(target,l.id,m.as_ref(),w)?;
        w=w.reserve(bytes)?;
    }
    w.check()?;
    if let Some(d)=staged{*doc=d;}
    Ok(())
}

fn map_paths(v:&mut Paths,map:&impl Fn([f64;2])->[f64;2])->Result<()>{
    let f=|p:Point|Point::from(map(p.xy()));
    for c in &mut v.items{
        let pivot=c.bounds().ok_or(INVALID)?.center();
        let center=f(pivot);
        let u=f(pivot+Point::new(1.,0.))-center;
        let t=f(pivot+Point::new(0.,1.))-center;
        let origin=center-u*pivot.x-t*pivot.y;
        let m=Affine([u.x,u.y,t.x,t.y,origin.x,origin.y]);
        let mut affine=m.valid();
        for n in &mut c.nodes{
            for p in [&mut n.at,&mut n.enter,&mut n.exit]{
                let next=f(*p);
                if !next.valid(){return Err(RANGE.into());}
                affine&=(m.map(*p)-next).norm()<=1e-5;
                *p=next;
            }
        }
        if affine{
            if let Some(g)=&mut c.shape{g.matrix=g.matrix.then(m);}
        }else{c.shape=None;}
        let scale=m.det().abs().sqrt();
        if scale.is_finite()&&scale>0.{
            c.width=(c.width*scale).clamp(0.1,2400.);
            c.style.scale=(c.style.scale*scale).clamp(2.,512.);
            if let Some(a)=&mut c.style.arrow&&a.unit==Unit::Pixel{
                a.length=(a.length*scale).clamp(0.1,2400.);a.width=(a.width*scale).clamp(0.1,2400.);
            }
            let dir=Point::from_angle(c.style.angle.to_radians());
            let dir=u*dir.x+t*dir.y;
            c.style.angle=dir.y.atan2(dir.x).to_degrees();
        }
    }
    v.validate()
}
fn patch_vector(value:&mut Value,map:&impl Fn([f64;2])->[f64;2])->Result<bool>{
    if value.get("items").and_then(Value::as_array).is_none_or(Vec::is_empty){return Ok(false);}
    let Some(mut vector)=paths(value)? else{return Ok(false);};
    map_paths(&mut vector,map)?;
    for (raw,c) in value["items"].as_array_mut().ok_or(INVALID)?.iter_mut().zip(&vector.items){
        // Preserve unknown keys, including extensions on individual handles.
        for (old,n) in raw["nodes"].as_array_mut().ok_or(INVALID)?.iter_mut().zip(&c.nodes){
            old["x"]=json!(n.at.x);old["y"]=json!(n.at.y);
            for (name,p) in [("enter",n.enter),("exit",n.exit)]{
                old[name]["x"]=json!(p.x);old[name]["y"]=json!(p.y);
            }
        }
        raw["width"]=json!(c.width);
        if let Some(g)=&c.shape{raw["shape"]["matrix"]=encode(&g.matrix)?;}
        else if raw["shape"].is_object(){raw.as_object_mut().ok_or(INVALID)?.remove("shape");}
        if let Some(style)=raw.get_mut("style").filter(|s|s.is_object()){
            if style.get("scale").is_some(){style["scale"]=json!(c.style.scale);}
            if style.get("angle").is_some()||c.style.ink!=Fill::Solid{style["angle"]=json!(c.style.angle);}
            if let Some(a)=&c.style.arrow&&a.unit==Unit::Pixel{
                style["arrow"]["width"]=json!(a.width);style["arrow"]["length"]=json!(a.length);
            }
        }
    }
    Ok(true)
}
/// The editor transforms the raster planes. This transaction updates the
/// editable metadata without touching pixel caches or unlinked layer masks.
pub fn transform(d:&mut Document,ids:Option<&[u64]>,map:impl Fn([f64;2])->[f64;2])->Result<()>{
    let mut patches=Vec::new();
    let mut root_patch=None;
    if ids.is_none()&&d.metadata.contains_key(ROOT){
        let mut root=unpack(d.metadata.get(ROOT))?;
        let mut changed=false;
        if let Some(extra)=root.get_mut("extra").and_then(Value::as_object_mut){
            if let Some(work)=extra.get_mut("workPath"){changed|=patch_vector(work,&map)?;}
            if let Some(rows)=extra.get_mut("paths").and_then(|v|v.get_mut("items")).and_then(Value::as_array_mut){
                if rows.len()>MAX_PATHS{return Err(RANGE.into());}
                for row in rows{
                    if let Some(v)=row.get_mut("vector"){changed|=patch_vector(v,&map)?;}
                }
            }
        }
        if changed{root_patch=Some(pack(&root)?);}
    }
    for (i,l) in d.layers.iter().enumerate(){
        if ids.is_some_and(|v|!v.contains(&l.id))||!l.metadata.contains_key(ROW){continue;}
        let mut row=unpack(l.metadata.get(ROW))?;
        let mut changed=false;
        for key in ["vector","vectorMask"]{
            if key=="vectorMask"&&ids.is_some()&&row["vectorMaskLinked"]==false{continue;}
            if let Some(v)=row.get_mut(key){changed|=patch_vector(v,&map)?;}
        }
        if changed{patches.push((i,pack(&row)?));}
    }
    if let Some(root)=root_patch{d.metadata.insert(ROOT.into(),root);}
    for (i,value) in patches{d.layers[i].metadata.insert(ROW.into(),value);}
    Ok(())
}
