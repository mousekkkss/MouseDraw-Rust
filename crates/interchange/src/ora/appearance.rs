//! The standard ORA layer remains a paintable PNG. Optional controls and
//! original pixels are accepted together only while the PNG is unchanged.
use super::*;
use mousedraw_canvas::{effect,style};
use mousedraw_style::Style;
use mousedraw_fill as fill;
use serde_json::{Value,json};
use std::sync::Arc;

const MAX:usize=8<<20;
const TILE:usize=90<<20;
pub(super) const FALLBACK:&str="部分样式或图案参数过大，已保留可见图层，请使用 MDS 继续编辑原始参数";
pub(super) const GROUP:&str="组样式、通道限制或挖空可能依赖背景，其他 OpenRaster 软件请核对合成图";

fn clean(value:&mut Style)->Result<()>{
    value.extra.clear();
    for step in &mut value.items{
        step.extra.clear();
        if let Some(data)=&step.ramp{
            let mut r=serde_json::from_value::<fill::Ramp>((**data).clone()).map_err(|_|BAD_EXT)?;
            r.validate()?;
            step.ramp=Some(Arc::new(serde_json::to_value(r).map_err(err)?));
        }
        if let Some(s)=&step.swatch{s.pixels()?;}
    }
    value.validate()
}

pub(super) struct Prepared{content:Value,texture:Option<Vec<u8>>}
impl Prepared{
    pub fn prepare(doc:&Document,l:&Layer,free:usize,ctx:&Context,notes:&mut Vec<String>)->Result<Option<Self>>{
        let Some(record)=l.metadata.get(effect::OLD_ROW)else{return Ok(None)};
        if !record.contains("\"style\"")&&!record.contains("\"gradient\""){return Ok(None);}
        if record.len()>MAX||record.len()>free/8{return Err(FALLBACK.into());}
        let mut content=json!({"version":1,"size":doc.dimensions(),"group":l.group});
        let mut texture=None;
        if let Some(mut s)=style::read(l)?{
            clean(&mut s)?;
            if s.active()&&(l.group||s.knockout!=mousedraw_style::Knockout::None||s.channels!=[true;3]
                ||s.blend_if.values().any(|g|g.active())){
                note(notes,GROUP);
            }
            content["style"]=serde_json::to_value(s).map_err(err)?;
        }
        if !l.group&&effect::gradient(l)&&!effect::has_stack(l){
            let mut spec=fill::open(l)?;
            let mut w=fill::Work::new(ctx,free.saturating_sub(record.len()*4));
            if let Some(pixels)=fill::pattern_tile(doc,&spec,&mut w)?{
                let Some(fill::Material::Pattern(pattern))=&mut spec.fill else{return Err(BAD_EXT.into())};
                let raw=fill::preset::encode_texture(&pattern.tile,&pixels,&mut w)?;
                if raw.len()>TILE{return Err(FALLBACK.into());}
                pattern.tile.attachment=None;pattern.tile.data=None;
                content["texture"]=json!(format!("data/{}-pattern.json",l.id));
                content["texture_hash"]=json!(digest(&raw));
                texture=Some(raw);
            }
            content["gradient"]=serde_json::to_value(&spec).map_err(err)?;
        }
        if content.get("gradient").is_none()&&content.get("style").is_none(){return Ok(None);}
        if content.to_string().len().saturating_add(512)>MAX{return Err(FALLBACK.into());}
        Ok(Some(Self{content,texture}))
    }
    pub fn write<W:Write+Seek>(mut self,zip:&mut ZipWriter<W>,l:&Layer,text:&mut String,
        visible:&str,original:&str,ctx:&Context)->Result<()>{
        if let Some(raw)=self.texture{
            let src=self.content["texture"].as_str().ok_or(BAD_EXT)?;
            start(zip,src)?;
            for chunk in raw.chunks(65536){ctx.checkpoint()?;zip.write_all(chunk).map_err(err)?;}
        }
        self.content["visible"]=json!(visible);
        self.content["original"]=json!(original);
        let raw=serde_json::to_vec(&self.content).map_err(err)?;
        let key=format!("data/{}-appearance.json",l.id);
        start(zip,&key)?;
        for chunk in raw.chunks(65536){ctx.checkpoint()?;zip.write_all(chunk).map_err(err)?;}
        text.push_str(&format!(r#" md:appearance="{key}" md:appearance-hash="{}""#,digest(&raw)));
        Ok(())
    }
}
pub(super) fn isolated(doc:&Document,l:&Layer)->Document{
    let mut layer=l.clone();
    layer.clip=false;layer.parent=None;layer.visible=true;
    layer.opacity=65535;layer.blend=Blend::Normal;
    let mut scene=doc.clone();
    scene.layers=vec![layer];scene.active=l.id;scene.edit_mask=false;
    scene.paper=None;scene.selection=None;
    scene
}
impl<R:Read+Seek> Reader<'_,R>{
    pub(super) fn appearance(&mut self,node:Node<'_,'_>,l:&mut Layer,at:[i32;2])->Result<()>{
        let baked=flag(node,"baked-style");
        let Some(src)=node.attribute((NS,"appearance"))else{
            if baked||node.attribute((NS,"appearance-hash")).is_some(){return Err(BAD_EXT.into());}
            return Ok(());
        };
        if at!=[0,0]||!src.starts_with("data/")||!src.ends_with("-appearance.json"){return Err(BAD_EXT.into());}
        let data=bytes(&mut self.zip,src,MAX.min(self.free/8),self.ctx)?;
        let hash=node.attribute((NS,"appearance-hash")).ok_or(BAD_EXT)?;
        confirm(&data,Some(hash))?;
        self.total=self.total.checked_sub(data.len()as u64).ok_or(LIMIT)?;
        let mut v:Value=serde_json::from_slice(&data).map_err(|_|BAD_EXT)?;
        if v["version"]!=1||v["group"]!=l.group||v["size"]!=json!(self.doc.dimensions()){return Err(BAD_EXT.into());}
        if !l.group{
            let shown=node.attribute((NS,"visible-hash")).ok_or(BAD_EXT)?;
            let raw=node.attribute((NS,"source-hash")).unwrap_or(shown);
            if v["visible"]!=shown||v["original"]!=raw{return Err(BAD_EXT.into());}
        }
        let before=l.metadata.get(effect::OLD_ROW).map_or(0,|s|s.len());
        let mut draft=None;
        let mut w=fill::Work::new(self.ctx,self.free-data.len()*5);
        if let Some(value)=v.get_mut("gradient"){
            if l.group||effect::protected(l){return Err(BAD_EXT.into());}
            let mut model=fill::Spec::from_value(value.take())?;
            if let Some(fill::Material::Pattern(pat))=&model.fill{
                if pat.tile.data.is_some()||pat.tile.attachment.is_some(){return Err(BAD_EXT.into());}
                let name=v["texture"].as_str().filter(|s|s.starts_with("data/")&&s.ends_with("-pattern.json")).ok_or(BAD_EXT)?;
                let raw=bytes(&mut self.zip,name,TILE.min(w.remaining()/3),self.ctx)?;
                self.total=self.total.checked_sub(raw.len()as u64).ok_or(LIMIT)?;
                confirm(&raw,Some(v["texture_hash"].as_str().ok_or(BAD_EXT)?))?;
                w.reserve(raw.len())?;
                let (tile,pixels)=fill::preset::decode_texture(&raw,&mut w)?;
                if tile.size()!=pat.tile.size(){return Err(BAD_EXT.into());}
                self.total=self.total.checked_sub(8*u64::from(tile.width)*u64::from(tile.height)).ok_or(LIMIT)?;
                // Attach only to a private directory until all metadata,
                // hashes and editable controls have passed validation.
                let mut parts=Document::new(1,1,Depth::Sixteen)?;
                if let Some(index)=self.doc.metadata.get("mds1.parts"){
                    parts.metadata.insert("mds1.parts".into(),index.clone());
                }
                for (k,x) in &self.doc.assets{
                    if k.starts_with("mds1.asset."){parts.assets.insert(k.clone(),x.clone());}
                }
                fill::embed(&mut parts,&mut model,&pixels,&mut w)?;
                draft=Some(parts);
            }
            fill::save(l,&model)?;
        }
        if let Some(value)=v.get_mut("style"){
            let mut model=Style::read(value.take())?;
            clean(&mut model)?;
            if !l.group&&baked!=model.active(){return Err(BAD_EXT.into());}
            style::write(l,&model)?;
        }else if baked{return Err(BAD_EXT.into());}
        let added=l.metadata.get(effect::OLD_ROW).map_or(0,|s|s.len()).saturating_sub(before);
        if added>MAX{return Err(BAD_EXT.into());}
        let files=draft.as_ref().map_or(0,|d|d.assets.iter().filter(|(k,_)|!self.doc.assets.contains_key(*k)).map(|(_,x)|x.len()).sum::<usize>());
        self.free=self.free.checked_sub(added+files+1024).ok_or(LIMIT)?;
        if let Some(mut dir)=draft{
            if let Some(index)=dir.metadata.remove("mds1.parts"){self.doc.metadata.insert("mds1.parts".into(),index);}
            self.doc.assets.extend(dir.assets);
        }
        Ok(())
    }
}
