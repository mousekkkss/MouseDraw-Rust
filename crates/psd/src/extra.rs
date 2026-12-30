//! Non-canvas data that cannot be represented by a pixel tile alone.
use super::*;
use serde_json::{Value,json};
use sha2::{Digest,Sha256};
use std::sync::Arc;

pub(super) const SPILL:&str="psd.outside";
pub(super) const TAGS:&str="psd.tagged";
pub(super) const ADVANCED:&str="部分文字、样式或智能对象以兼容像素显示，请核对合成图和原文件";
pub(super) const MISSING:&str="部分原生属性没有对应的编辑器，请保留原始文件";
pub(super) fn editable(key:&[u8;4])->bool{
    matches!(key,b"TySh"|b"tySh"|b"SoLd"|b"PlLd"|b"plLd"|b"SoLE"|b"mDfx"|b"vogk"|b"vstk"|b"vscg"|b"vmsk"|b"vsms"|
        b"lfx2"|b"lrFX"|b"lmfx"|b"lfxs"|b"SoCo"|b"GdFl"|b"PtFl"|b"brit"|b"levl"|b"curv"|b"expA"|b"vibA"|
        b"hue2"|b"hue "|b"CgEd"|b"mDaj"|b"blnc"|b"blwh"|b"phfl"|b"mixr"|b"clrL"|b"nvrt"|b"post"|b"thrs"|b"grdm"|b"selc"|
        b"mDfi"|b"mDsx"|b"tsly"|b"brst"|b"clbl"|b"infx"|b"knko"|b"lmgm"|b"vmgm"|b"shmd"|b"fxrp"|b"artb")
}
pub(super) fn global(key:&[u8;4])->bool{
    // Keep embedded bytes as inert data. Never resolve links on disk.
    matches!(key,b"lnkD"|b"lnk2"|b"lnk3"|b"PatS"|b"Patt"|b"Pat2"|b"Pat3"|b"Txt2"|b"FMsk")
}
pub(super) fn resource(id:u16)->bool{
    matches!(id,1007|1025|1032|1037|1049|1050|1053|1065|1077|1092|1097|2000..=2999)
}
pub(super) type Block=([u8;4],Vec<u8>);
pub(super) fn keep<R:Read+Seek>(r:&mut Input<R>,key:[u8;4],list:&mut Vec<Block>,b:&mut Budget<'_>)->Res<()>{
    let len=usize::try_from(r.remaining()).map_err(|_|LIMIT)?;
    let pattern=matches!(&key,b"Patt"|b"Pat2"|b"Pat3");
    let cap=if pattern{160<<20}else{64<<20};
    if len>cap||len.saturating_mul(if pattern{2}else{3})>b.free||list.len()>=128{
        b.preserve(MISSING);
        return Ok(());
    }
    b.claim(len+512)?;
    list.push((key,r.bytes(len)?));
    Ok(())
}
pub(super) fn register(doc:&mut Document,id:u64,mut blocks:Vec<Block>)->Vec<String>{
    let mut keys=vec![];
    for (i,(tag,value)) in blocks.drain(..).enumerate(){
        let label=format!("psd.block.{id}.{i}.{}",String::from_utf8_lossy(&tag));
        doc.assets.insert(label.clone(),value.into());
        keys.push(label);
    }
    keys
}
pub(super) fn keys(value:Option<&Arc<str>>)->Vec<String>{
    value.filter(|s|s.len()<=65536).and_then(|s|serde_json::from_str::<Vec<String>>(s).ok())
        .filter(|k|k.len()<=128).unwrap_or_default()
}
pub(super) fn tag(label:&str)->Option<[u8;4]>{
    if !label.starts_with("psd.block."){return None;}
    label.rsplit_once('.')?.1.as_bytes().try_into().ok()
}
pub(super) fn fingerprint(layer:&Layer,ctx:&Context)->Res<String>{
    let mut digest=Sha256::new();
    for (key,page) in layer.pixels.iter(){
        ctx.checkpoint()?;
        for n in key{digest.update(n.to_le_bytes());}
        for y in 0..mousedraw_canvas::SIDE{
            let span=page.row(y);
            let mut bytes=[0;1024];
            for (i,p) in span.iter().enumerate(){
                for (k,c) in p.iter().enumerate(){bytes[8*i+k*2..8*i+k*2+2].copy_from_slice(&c.to_le_bytes());}
            }
            digest.update(&bytes[..span.len()*8]);
        }
    }
    Ok(format!("{:x}",digest.finalize()))
}
pub(super) fn bind(doc:&mut Document,l:&mut Layer,blocks:Vec<Block>,ctx:&Context)->Res<()>{
    if blocks.is_empty(){return Ok(());}
    let labels=register(doc,l.id,blocks);
    let hash=fingerprint(l,ctx)?;
    l.metadata.insert(TAGS.into(),json!({"keys":labels,"hash":hash,"size":doc.dimensions()}).to_string().into());
    Ok(())
}
pub(super) fn reusable(doc:&Document,l:&Layer,b:&mut Budget<'_>)->Res<Vec<String>>{
    let Some(data)=l.metadata.get(TAGS)else{return Ok(vec![]);};
    let v:Value=serde_json::from_str(data).map_err(|_|BAD)?;
    if v["size"]==json!(doc.dimensions())&&v["hash"]==fingerprint(l,b.ctx)?{
        let labels:Vec<String>=serde_json::from_value(v["keys"].clone()).map_err(|_|BAD)?;
        if labels.len()>128{return Err(BAD.into());}
        return Ok(labels);
    }
    b.warn("部分图层的像素已改变，相应的原生对象没有覆盖新笔迹。请保留 MDS 正本");
    Ok(vec![])
}

/// Store only pixels outside the document. Two clipped ends of a scanline
/// share a single buffer, without allocating a canvas encompassing the margin.
pub(super) struct Overflow{
    rect:Bounds,
    inside:Bounds,
    stride:usize,
    bytes:Vec<u8>,
}
fn extent(r:Bounds)->u64{u64::from(r.w)*u64::from(r.h)}
impl Overflow{
    pub fn new(rect:Bounds,h:Header,b:&mut Budget<'_>)->Res<Option<Self>>{
        let inside=rect.intersect(h.rectangle());
        let size=(extent(rect)-extent(inside))*h.stride() as u64;
        if size==0{return Ok(None);}
        if size>64<<20||size*2>b.free as u64{
            b.preserve("画布外像素超过当前预算，已保留画布内结果。请保留原始文件");
            return Ok(None);
        }
        b.claim(size as usize+512)?;
        let mut bytes=Vec::with_capacity(size as usize+32);
        bytes.extend_from_slice(b"MXP1");
        for x in [h.width,h.height,h.stride() as u32]{bytes.extend_from_slice(&x.to_be_bytes());}
        for x in rect.edges(){bytes.extend_from_slice(&x.to_be_bytes());}
        Ok(Some(Self{rect,inside,stride:h.stride(),bytes}))
    }
    pub fn row(&mut self,y:u32,line:&[u8]){
        let y=self.rect.y+y as i32;
        if self.inside.empty()||y<self.inside.y||y>=self.inside.bottom(){
            self.bytes.extend_from_slice(line);
        }else{
            let first=(self.inside.x-self.rect.x) as usize*self.stride;
            let last=first+self.inside.w as usize*self.stride;
            self.bytes.extend_from_slice(&line[..first]);
            self.bytes.extend_from_slice(&line[last..]);
        }
    }
    pub fn store(self,doc:&mut Document,l:&mut Layer,id:i16){
        let key=format!("psd.extra.{}.{id}",l.id);
        doc.assets.insert(key.clone(),self.bytes.into());
        l.metadata.insert(format!("{SPILL}.{id}"),json!(key).to_string().into());
    }
}
#[derive(Clone,Copy)]
pub(super) struct Border<'a>{
    pub rect:Bounds,
    inside:Bounds,
    stride:usize,
    data:&'a [u8],
}
impl<'a> Border<'a>{
    pub fn load(doc:&'a Document,l:&Layer,id:i16,b:&mut Budget<'_>)->Res<Option<Self>>{
        let Some(label)=l.metadata.get(&format!("{SPILL}.{id}"))else{return Ok(None);};
        let key:String=serde_json::from_str(label).map_err(|_|BAD)?;
        if !key.starts_with("psd.extra."){return Err(BAD.into());}
        let data=doc.assets.get(&key).ok_or(BAD)?;
        if data.len()<32||&data[..4]!=b"MXP1"{return Err(BAD.into());}
        let get=|i:usize|u32::from_be_bytes(data[i..i+4].try_into().expect("checked header"));
        if [get(4),get(8)]!=doc.dimensions(){
            b.warn("画布已换尺寸，原始画布外像素仅保留在 MDS 中");
            return Ok(None);
        }
        let stride=get(12) as usize;
        if !(1..=2).contains(&stride){return Err(BAD.into());}
        let rect=Bounds::from_edges([16,20,24,28].map(|i|get(i) as i32))?;
        let inside=rect.intersect(Bounds{x:0,y:0,w:doc.width,h:doc.height});
        let n=(extent(rect)-extent(inside))*stride as u64;
        let data=&data[32..];
        if n!=data.len() as u64{return Err(BAD.into());}
        Ok(Some(Self{rect,inside,stride,data}))
    }
    fn row_offset(&self,y:i32)->usize{
        let skipped=if self.inside.empty(){0}else{
            y.saturating_sub(self.inside.y).clamp(0,self.inside.h as i32)as usize*self.inside.w as usize
        };
        (y-self.rect.y)as usize*self.rect.w as usize-skipped
    }
    pub fn at(&self,x:i32,y:i32)->Option<u16>{
        if x<self.rect.x||x>=self.rect.right()||y<self.rect.y||y>=self.rect.bottom(){return None;}
        let mut offset=self.row_offset(y)+(x-self.rect.x)as usize;
        if !self.inside.empty()&&(self.inside.y..self.inside.bottom()).contains(&y){
            if (self.inside.x..self.inside.right()).contains(&x){return None;}
            if x>=self.inside.right(){offset-=self.inside.w as usize;}
        }
        Some(self.value(offset))
    }
    pub fn visit(&self,y:i32,mut emit:impl FnMut(i32,u16)){
        if y<self.rect.y||y>=self.rect.bottom(){return;}
        let mut offset=self.row_offset(y);
        let overlap=!self.inside.empty()&&y>=self.inside.y&&y<self.inside.bottom();
        for x in self.rect.x..self.rect.right(){
            if overlap&&(self.inside.x..self.inside.right()).contains(&x){continue;}
            emit(x,self.value(offset));
            offset+=1;
        }
    }
    pub fn write(&self,into:Bounds,y:i32,line:&mut [u8],step:usize){
        self.visit(y,|x,v|channels::put(line,(x-into.x)as usize,step,v));
    }
    pub fn value(&self,i:usize)->u16{channels::value(self.data,i,self.stride)}
}
