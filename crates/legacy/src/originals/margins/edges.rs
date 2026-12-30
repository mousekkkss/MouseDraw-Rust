//! Convert only the legacy image and mask references about to be transformed.
//! The source directory and compressed attachments stay intact. Retiring
//! only a consumed row field prevents a second expansion from painting an
//! already revealed strip over later edits.
use super::*;
use mousedraw_canvas::{Layer,Coord,effect,history::comps::{EDGE_PREFIX,strips}};
use std::borrow::Cow;

const COLLISION:&str="旧版条带与已有画布外像素不一致，请保留原件，未执行变换";
const KEYS:[&str;2]=["image","mask"];
const ROLES:[&str;2]=["pixels","mask"];
type Source=(usize,u16);

struct Row{
    index:usize,
    packed:Arc<str>,
    sources:[Option<Source>;2],
}

impl Margins{
    /// Fast negative on documents which never used legacy strips. An
    /// affirmative hint is never sufficient to accept an attachment.
    pub fn possible(d:&Document)->bool{
        d.metadata.get(manifest::ROOT).is_some_and(|v|v.len()>HEAD_LIMIT||v.contains("\"margins\"")||v.contains("\\u"))
    }

    /// Layered exporters can inspect visible and exterior pixels together
    /// without altering the original document, even for nested exports.
    /// Tile directories, selections and attachment bodies are COW.
    pub fn for_export<'a>(d:&'a Document,cap:usize,ctx:&Context)->Result<(Cow<'a,Document>,usize)>{
        ctx.checkpoint()?;
        if !Self::possible(d){return Ok((Cow::Borrowed(d),0));}
        let mut room=Budget(cap);
        room.spend(size_of::<Document>()+d.layers.len()*size_of::<Layer>())?;
        for key in d.metadata.keys().chain(d.assets.keys()).chain(d.planes.keys()){
            room.spend(key.len()+224)?;
        }
        for layer in &d.layers{
            ctx.checkpoint()?;
            room.spend(layer.name.len()+128)?;
            for key in layer.metadata.keys(){room.spend(key.len()+192)?;}
        }
        let mut candidate=d.clone();
        let cost=Self::prepare_edges(&mut candidate,room.0,ctx,|_|Ok([true;2]))?;
        if cost==0{return Ok((Cow::Borrowed(d),0));}
        room.spend(cost)?;
        Ok((Cow::Owned(candidate),cap-room.0))
    }

    /// Select image / mask separately. The caller owns the surrounding
    /// geometry transaction. Nothing is installed until all selected strips
    /// have passed directory, block and budget checks.
    pub fn prepare_edges(d:&mut Document,cap:usize,ctx:&Context,
        mut select:impl FnMut(&Layer)->Result<[bool;2]>)->Result<usize>{
        if !Self::possible(d){return Ok(0);}
        ctx.checkpoint()?;
        if d.metadata.get(manifest::ROOT).is_some_and(|v|v.len()>HEAD_LIMIT){return Err(RANGE.into());}
        let mut b=Budget(cap);
        let slots={
            let mut scratch=Budget(cap);
            let root=directory(d,&mut scratch,ctx)?;
            let Some(v)=nonnull(&root,"margins")else{return Ok(0);};
            let table=v.as_object().filter(|v|v.len()<=1024).ok_or(INVALID_MARGIN)?;
            let charge=table.len()*96;
            scratch.spend(charge)?;b.spend(charge)?;
            table.keys().map(|name|number(name)).collect::<Result<BTreeSet<_>>>()?
        };
        if slots.is_empty(){return Ok(0);}
        let mut rows=Vec::new();
        let mut roles=[0u8;1024];
        let mut work=cap;
        let mut retained=0usize;
        for (index,l) in d.layers.iter().enumerate(){
            ctx.checkpoint()?;
            let Some(raw)=l.metadata.get(manifest::ROW)else{continue;};
            let selected=select(l)?;
            let live=[!l.group,l.mask.is_some()];
            if !live[0]&&!live[1]{continue;}
            work=work.checked_sub(raw.len()).ok_or(BUDGET)?;
            let mut scratch=Budget(b.0);
            let mut v=directory::parse_json(raw.as_bytes(),&mut scratch)?;
            let fields=v.as_object_mut().ok_or(DAMAGED)?;
            let mut sources=[None;2];
            for i in 0..2{
                if !live[i]{continue;}
                let Some(value)=fields.get(KEYS[i]).filter(|v|!v.is_null())else{continue;};
                let slot=count(value)?;
                if !slots.contains(&slot){continue;}
                roles[slot]|=1<<i;
                if !selected[i]||i==0&&effect::smart(l){continue;}
                sources[i]=Some((slot,if i==1{l.mask_default}else{0}));
                fields.remove(KEYS[i]);
            }
            if sources==[None,None]{continue;}
            scratch.need(raw.len().saturating_mul(3)+1024)?;
            let packed=v.to_string();
            if packed.len()>8<<20{return Err(RANGE.into());}
            let charge=packed.len()+1024;
            b.spend(charge)?;
            retained+=charge;
            rows.push(Row{index,packed:packed.into(),sources});
        }
        if rows.is_empty(){return Ok(0);}
        // Duplicating an image or a mask can preserve its typed number.
        // An auxiliary plane or a different role cannot claim that number.
        for row in &rows{
            for (slot,_) in row.sources.into_iter().flatten(){
                if roles[slot]!=1&&roles[slot]!=2||d.planes.contains_key(&manifest::plane_key(slot)){
                    return Err(WRONG.into());
                }
            }
        }
        let book=Self::parse(d,&mut b,ctx)?;
        let mut cache=BTreeMap::<Source,Option<Arc<str>>>::new();
        let mut additions=BTreeMap::<String,Arc<[u8]>>::new();
        let mut pixels=cap.saturating_mul(2).min(512<<20);
        for row in &rows{
            for (i,source) in row.sources.into_iter().enumerate(){
                let Some(source)=source else{continue;};
                let key=format!("{EDGE_PREFIX}{}",ROLES[i]);
                if let std::collections::btree_map::Entry::Vacant(entry)=cache.entry(source){
                    b.spend(256)?;
                    let raw=book.native(source,d.dimensions(),b.0,&mut pixels,ctx)?;
                    let field=if raw.is_empty(){None}else{
                        let mut h=Sha256::new();
                        for chunk in raw.chunks(256<<10){ctx.checkpoint()?;h.update(chunk);}
                        let digest=format!("{:x}",h.finalize());
                        let name=format!("{EDGE_PREFIX}{digest}");
                        if let Some(existing)=d.assets.get(&name).or_else(||additions.get(&name)){
                            if existing.len()!=raw.len(){return Err(COLLISION.into());}
                            for (a,z) in existing.chunks(256<<10).zip(raw.chunks(256<<10)){
                                ctx.checkpoint()?;
                                if a!=z{return Err(COLLISION.into());}
                            }
                        }else{
                            let charge=raw.len()+512;
                            b.spend(charge)?;
                            retained+=charge;
                            additions.insert(name,raw.into());
                        }
                        Some(format!("\"{digest}\"").into())
                    };
                    entry.insert(field);
                }
                if let Some(prior)=d.layers[row.index].metadata.get(&key)
                    &&cache[&source].as_deref()!=Some(prior.as_ref()){return Err(COLLISION.into());}
            }
        }
        ctx.checkpoint()?;
        for row in rows{
            let layer=&mut d.layers[row.index];
            layer.metadata.insert(manifest::ROW.into(),row.packed);
            for (i,source) in row.sources.into_iter().enumerate(){
                if let Some(source)=source&&let Some(raw)=&cache[&source]{
                    layer.metadata.insert(format!("{EDGE_PREFIX}{}",ROLES[i]),raw.clone());
                }
            }
        }
        d.assets.extend(additions);
        Ok(retained)
    }

    fn native(&self,(id,alpha):Source,size:Coord,cap:usize,pixels:&mut usize,ctx:&Context)->Result<Vec<u8>>{
        let mut out=Vec::new();
        let base=[0,0,0,alpha];
        for strip in self.rows.get(&id).ok_or(INVALID_MARGIN)?{
            let rect=strip.rect;
            *pixels=pixels.checked_sub(rect.w*rect.h).ok_or(BUDGET)?;
            // High plane, low plane and one differential decoder buffer.
            let scratch=rect.w.min(SIDE)*rect.h.min(SIDE)*12+4096;
            let room=cap.checked_sub(scratch).ok_or(BUDGET)?/3;
            if out.len()>room{return Err(BUDGET.into());}
            let blocks=self.assets.get(&strip.slot).ok_or(INVALID_MARGIN)?;
            visit(rect,blocks,ctx,|x,y,row|{
                for (i,part) in row.chunks(tiles::SIDE).enumerate(){
                    let Some(first)=part.iter().position(|&p|p!=base)else{continue;};
                    let last=part.iter().rposition(|&p|p!=base).ok_or(INVALID_MARGIN)?;
                    let span=&part[first..=last];
                    let offset=(i*tiles::SIDE+first)as i32;
                    let extra=10+span.len()*8+if out.is_empty(){12}else{0};
                    if out.len()+extra>room.min(strips::MAX){return Err(BUDGET.into());}
                    out.try_reserve(extra).map_err(|_|BUDGET)?;
                    strips::append(&mut out,size,x+offset,y,span)?;
                }
                Ok(())
            })?;
        }
        Ok(out)
    }
}
