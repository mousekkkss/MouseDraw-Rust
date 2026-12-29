//! Assemble layer records only after the global pattern table is available.
use super::*;
use mousedraw_canvas::{effect as content,style as appearance};
use serde_json::{Value,json};
use tileset::Pool;
const RANGES:&str="psd.blend.ranges";
const FILL:&str="部分填充层只能按现有像素显示，已尽量保留原生填充数据";
const EFFECTS:&str="部分 Photoshop 图层样式无法编辑，完整外观可从兼容合成图查看";
const PATTERNS:&str="部分 Photoshop 图案表损坏或超过容量，其他图层仍可正常处理";

#[derive(Default)]
pub(crate) struct Row{pub ranges:Vec<u8>,pub blocks:Vec<extra::Block>}
#[derive(Default)]
pub(crate) struct Plan{pub pool:Pool,pub light:Option<[i32;2]>}
impl Plan{
    pub fn layer(&mut self,doc:&Document,l:&Layer,tags:&mut Vec<String>,b:&mut Budget<'_>)->Res<Row>{
        let mut row=Row::default();
        let is_fill=content::gradient(l);
        let is_style=l.metadata.get(content::OLD_ROW).is_some_and(|data|data.contains("\"style\""));
        if is_fill{
            tags.retain(|s|!extra::tag(s).as_ref().is_some_and(material::key));
            if l.group||content::has_stack(l)||content::adjustment(l){b.warn(FILL);}
            else{
                match material::encode(doc,l,&mut self.pool,b){
                    Ok(data)=>row.blocks.extend(data),
                    Err(_)=>{b.ctx.checkpoint()?;b.warn(FILL);}
                }
            }
        }
        if is_style{
            match appearance::read(l){
                Ok(Some(style))=>{
                    tags.retain(|s|!extra::tag(s).as_ref().is_some_and(surface::key));
                    if surface::encode(&style,l.group,self,&mut row,b).is_err(){
                        b.ctx.checkpoint()?;b.warn(EFFECTS);
                    }
                }
                Ok(None)=>{}
                Err(_)=>b.warn(EFFECTS),
            }
        }
        if row.ranges.is_empty(){row.ranges=stored_ranges(l);}
        let bytes=row.blocks.iter().map(|(_,v)|v.len()).sum::<usize>();
        b.claim(bytes+row.ranges.len())?;
        Ok(row)
    }
    pub fn resources<W:Write+Seek>(&self,w:&mut Output<W>)->Res<()>{
        if let Some([angle,altitude])=self.light{
            w.resource(1037,&angle.to_be_bytes())?;w.resource(1049,&altitude.to_be_bytes())?;
        }
        Ok(())
    }
    pub fn patterns<W:Write+Seek>(&self,w:&mut Output<W>,doc:&Document,b:&mut Budget<'_>)->Res<()>{
        if self.pool.data.is_empty(){return Ok(());}
        let old=extra::keys(doc.metadata.get(extra::TAGS)).into_iter()
            .filter(|label|extra::tag(label)==Some(*b"Patt"))
            .filter_map(|label|doc.assets.get(&label));
        w.put(b"8BIMPatt")?;
        w.section(false,4,|w|{
            w.put(&self.pool.data)?;
            let mut carry=self.pool.carry();
            for blob in old{carry.append_original(w,blob,b)?;}
            Ok(())
        })?;
        Ok(())
    }
}
fn stored_ranges(l:&Layer)->Vec<u8>{
    l.metadata.get(RANGES).filter(|v|v.len()<=4096)
        .and_then(|v|serde_json::from_str::<Vec<u8>>(v).ok())
        .filter(|v|v.len()<=520&&v.len().is_multiple_of(8)).unwrap_or_default()
}
pub(crate) fn read_ranges<R:Read+Seek>(r:&mut Input<R>,n:u64,l:&mut Layer,b:&mut Budget<'_>)->Res<()>{
    if n==0{return Ok(());}
    if n>520||!n.is_multiple_of(8){
        b.preserve(EFFECTS);return r.skip(n);
    }
    let bytes=r.bytes(n as usize)?;
    if bytes.chunks_exact(4).any(|s|s!=fx::OPEN){
        let text=json!(bytes).to_string();
        b.claim(text.len()+128)?;
        l.metadata.insert(RANGES.into(),text.into());
    }
    Ok(())
}
fn resource(doc:&Document,key:u16)->Option<i32>{
    let raw=doc.assets.get(&format!("psd.resource.{key}"))?;
    Some(i32::from_be_bytes(raw.get(..4)?.try_into().ok()?))
}
fn labels(l:&Layer)->Vec<String>{
    l.metadata.get(extra::TAGS).filter(|v|v.len()<=65536)
        .and_then(|v|serde_json::from_str::<Value>(v).ok())
        .and_then(|mut v|serde_json::from_value(v["keys"].take()).ok())
        .filter(|v:&Vec<String>|v.len()<=128).unwrap_or_default()
}
fn remove(doc:&mut Document,layer:&mut Layer,mut labels:Vec<String>,style:bool,fill:bool,b:&mut Budget<'_>)->Res<()>{
    let old_len=labels.len();
    labels.retain(|label|{
        let Some(k)=extra::tag(label)else{return true};
        if !(style&&surface::key(&k)||fill&&material::key(&k)){return true;}
        if let Some(v)=doc.assets.remove(label){b.free=b.free.saturating_add(v.len());}
        false
    });
    if labels.len()==old_len{return Ok(());}
    if labels.is_empty(){layer.metadata.remove(extra::TAGS);}
    else{
        let hash=extra::fingerprint(layer,b.ctx)?;
        let kept=json!({"keys":labels,"hash":hash,"size":doc.dimensions()});
        layer.metadata.insert(extra::TAGS.into(),kept.to_string().into());
    }
    Ok(())
}
pub(crate) fn import(doc:&mut Document,b:&mut Budget<'_>)->Res<Pool>{
    let mut pool=Pool::default();
    let light=resource(doc,1037).map(|a|[a,resource(doc,1049).unwrap_or(30)]);
    let mut preserve=false;
    let global=extra::keys(doc.metadata.get(extra::TAGS));
    let pattern=|s:&str|matches!(extra::tag(s).as_ref(),Some(b"Patt"|b"Pat2"|b"Pat3"));
    for label in global.iter().filter(|s|pattern(s)){
        if let Some(raw)=doc.assets.get(label)&&pool.collect(raw,b).is_err(){
            b.ctx.checkpoint()?;b.preserve(PATTERNS);preserve=true;
        }
    }
    let mut touched=false;
    for i in 0..doc.layers.len(){
        let source=&doc.layers[i];
        if !source.metadata.contains_key(extra::TAGS)&&!source.metadata.contains_key(RANGES){continue;}
        b.ctx.checkpoint()?;
        let keys=labels(source);
        let records:Blocks=keys.iter().filter_map(|s|{
            let key=extra::tag(s)?;
            if !surface::key(&key)&&!material::key(&key){return None;}
            Some((key,doc.assets.get(s)?.clone()))
        }).collect();
        let ranges=stored_ranges(source);
        let has_style=!ranges.is_empty()||records.keys().any(surface::key);
        let has_fill=records.keys().any(material::key);
        if !has_style&&!has_fill{continue;}
        touched=true;
        let mut layer=source.clone();
        let mut fill=false;
        if has_fill{
            let mut candidate=layer.clone();
            match material::decode(doc,&mut candidate,&records,&pool,b){
                Ok(())=>{fill=true;layer=candidate;}
                Err(_)=>{b.ctx.checkpoint()?;b.preserve(FILL);preserve=true;}
            }
        }
        let mut style=false;
        if has_style{
            let before=b.free;
            let parsed=surface::decode(&records,&ranges,light,&pool,b);
            match parsed.and_then(|model|{
                if let Some(s)=model{appearance::write(&mut layer,&s)?;}
                Ok(())
            }){
                Ok(())=>{style=true;layer.metadata.remove(RANGES);}
                Err(_)=>{b.ctx.checkpoint()?;b.free=before;b.preserve(EFFECTS);preserve=true;}
            }
        }
        layer.metadata.remove("psd.fill.noPixels");
        let bytes=layer.metadata.get(content::OLD_ROW).map_or(0,|v|v.len());
        b.claim(bytes)?;
        drop(records);
        remove(doc,&mut layer,keys,style,fill,b)?;
        doc.layers[i]=layer;
    }
    if touched&&!preserve&&!pool.partial&&!doc.assets.contains_key("psd.resource.1065")&&global.iter().any(|s|pattern(s)){
        let mut kept=Vec::new();
        for label in global{
            if pattern(&label){
                if let Some(raw)=doc.assets.remove(&label){b.free+=raw.len();}
            }else{kept.push(label);}
        }
        if kept.is_empty(){doc.metadata.remove(extra::TAGS);}
        else{doc.metadata.insert(extra::TAGS.into(),json!(kept).to_string().into());}
    }
    Ok(pool)
}
