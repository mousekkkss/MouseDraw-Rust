//! Bridge PSD channel margins and the native, position-aware strip store.
use super::*;
use mousedraw_canvas::history::comps::{EDGE_PREFIX,strips::{self,Span}};
use sha2::{Digest,Sha256};
use extra::{Border,SPILL};

const WARNING:&str="画布外数据超过当前预算，保留了可用的原始通道，请另存 MDS";
fn hash(data:&[u8],ctx:&Context)->Res<String>{
    let mut digest=Sha256::new();
    for part in data.chunks(256<<10){ctx.checkpoint()?;digest.update(part);}
    Ok(format!("{:x}",digest.finalize()))
}
fn role(mask:bool)->String{format!("{EDGE_PREFIX}{}",if mask{"mask"}else{"pixels"})}
fn convert(doc:&Document,l:&Layer,mask:bool,gray:bool,b:&mut Budget<'_>)->Res<Option<Vec<u8>>>{
    let mut margins=[None;4];
    if mask{margins[3]=Border::load(doc,l,-2,b)?;}
    else{
        for (index,id) in [0,1,2,-1].into_iter().enumerate(){margins[index]=Border::load(doc,l,id,b)?;}
        if gray{margins[1]=margins[0];margins[2]=margins[0];}
    }
    let Some(rect)=margins.iter().flatten().next().map(|m|m.rect)else{return Ok(None);};
    if margins.iter().flatten().any(|m|m.rect!=rect)||rect.edges().iter().any(|v|v.unsigned_abs()>30_000_000){
        b.preserve(WARNING);return Ok(None);
    }
    let mut offset=0;
    let mut buf=Vec::new();
    let mut src=[[0u16;4];tiles::SIDE];
    let base=if mask{[0,0,0,l.mask_default]}else{[0;4]};
    let limit=(b.free/3).min(strips::MAX);
    for y in rect.y..rect.bottom(){
        if y.rem_euclid(32)==0{b.ctx.checkpoint()?;}
        let overlap=0<=y&&y<doc.height as i32;
        let left=if overlap{rect.right().min(0)}else{rect.right()};
        let right=if overlap{rect.x.max(doc.width as i32)}else{rect.right()};
        for (mut x,end) in [(rect.x,left),(right,rect.right())]{
            while x<end{
                let n=(end-x).min(tiles::EDGE as i32) as usize;
                for item in &mut src[..n]{
                    *item=margins.map(|border|border.map_or(0,|m|m.value(offset)));
                    offset+=1;
                }
                if let Some(first)=src[..n].iter().position(|p|*p!=base){
                    let last=src[..n].iter().rposition(|p|*p!=base).ok_or(BAD)?;
                    if buf.len()+22+(last+1-first)*8>limit{b.preserve(WARNING);return Ok(None);}
                    strips::append(&mut buf,doc.dimensions(),x+first as i32,y,&src[first..=last])?;
                }
                x+=n as i32;
            }
        }
    }
    Ok(Some(buf))
}
pub(super) fn import(doc:&mut Document,l:&mut Layer,gray:bool,b:&mut Budget<'_>)->Res<()>{
    if !l.metadata.keys().any(|k|k.starts_with(SPILL)){return Ok(());}
    for mask in [false,true]{
        let Some(bytes)=convert(doc,l,mask,gray,b)?else{continue;};
        for &id in if mask{&[-2i16][..]}else{&[0i16,1,2,-1][..]}{
            if let Some(label)=l.metadata.remove(&format!("{SPILL}.{id}")){
                let key:String=serde_json::from_str(&label).map_err(|_|BAD)?;
                if let Some(prev)=doc.assets.remove(&key){b.free=b.free.saturating_add(prev.len());}
            }
        }
        if !bytes.is_empty(){
            b.claim(bytes.len()+512)?;
            let id=hash(&bytes,b.ctx)?;
            l.metadata.insert(role(mask),format!("\"{id}\"").into());
            doc.assets.entry(format!("{EDGE_PREFIX}{id}")).or_insert_with(||bytes.into());
        }
    }
    Ok(())
}
pub(super) struct Rows<'a>{pub rect:Bounds,spans:Vec<Span<'a>>}
impl<'a> Rows<'a>{
    pub fn load(doc:&'a Document,l:&Layer,mask:bool,b:&mut Budget<'_>)->Res<Option<Self>>{
        let Some(label)=l.metadata.get(&role(mask))else{return Ok(None);};
        if label.len()!=66{return Err(BAD.into());}
        let digest:String=serde_json::from_str(label).map_err(|_|BAD)?;
        let raw=doc.assets.get(&format!("{EDGE_PREFIX}{digest}")).ok_or(BAD)?;
        if raw.len()>strips::MAX||hash(raw,b.ctx)?!=digest{return Err(BAD.into());}
        let mut rect=Bounds::default();
        let mut spans=Vec::new();
        strips::visit(raw,doc.dimensions(),|row|{
            if spans.len()%512==0{b.ctx.checkpoint()?;}
            b.claim(64).map_err(|e|e.0)?;
            rect=rect.union(Bounds{x:row.x,y:row.y,w:row.width()as u32,h:1}).map_err(|e|e.0)?;
            spans.push(row);
            Ok(())
        })?;
        spans.sort_unstable_by_key(|s|(s.y,s.x));
        if spans.windows(2).any(|pair|pair[0].y==pair[1].y&&pair[0].x+pair[0].width()as i32>pair[1].x){
            return Err(BAD.into());
        }
        Ok(Some(Self{rect,spans}))
    }
    pub fn write(&self,into:Bounds,y:i32,channel:usize,line:&mut [u8],stride:usize){
        let i=self.spans.partition_point(|s|s.y<y);
        for span in self.spans[i..].iter().take_while(|s|s.y==y){
            let x=(span.x-into.x)as usize;
            let offset=channel*2;
            for (j,p) in span.bytes.chunks_exact(8).enumerate(){
                let v=u16::from_le_bytes([p[offset],p[offset+1]]);
                channels::put(line,x+j,stride,v);
            }
        }
    }
}
