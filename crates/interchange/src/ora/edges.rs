//! Convert positioned OpenRaster PNG rows to the same sparse exterior
//! spans used by native layer moves and Photoshop channels.
use super::*;
use mousedraw_canvas::{Coord,history::comps::{EDGE_PREFIX,strips}};
use std::{collections::BTreeMap,sync::Arc};
mod store;
pub(super) use store::{Surface,Plan,Proof};

#[derive(Default)]
pub(super) struct Pending(BTreeMap<String,Arc<[u8]>>);

fn hash(data:&[u8],ctx:&Context)->Result<String>{
    let mut state=Sha256::new();
    for chunk in data.chunks(256<<10){ctx.checkpoint()?;state.update(chunk);}
    Ok(format!("{:x}",state.finalize()))
}

impl Pending{
    pub(super) fn clear(&mut self){self.0.clear();}
    pub(super) fn commit(&mut self,d:&mut Document){d.assets.extend(std::mem::take(&mut self.0));}
}

#[cfg(test)]
mod tests;

pub(super) fn capture(output:&mut Vec<u8>,size:Coord,x:i32,y:i32,row:&[Color],free:&mut usize)->Result<()>{
    let extra=10+row.len()*8+if output.is_empty(){12}else{0};
    if output.len()+extra>strips::MAX{return Err(LIMIT.into());}
    *free=free.checked_sub(3*extra).ok_or(LIMIT)?;
    output.try_reserve(extra).map_err(|_|LIMIT)?;
    strips::append(output,size,x,y,row)
}

impl<R:Read+Seek> Reader<'_,R>{
    fn stage(&mut self,l:&mut Layer,role:&str,raw:Vec<u8>,digest:String)->Result<()>{
        let field=format!("{EDGE_PREFIX}{role}");
        if l.metadata.contains_key(&field){return Err(BAD_EXT.into());}
        let key=format!("{EDGE_PREFIX}{digest}");
        let available=self.free.checked_sub(512).ok_or(LIMIT)?;
        if available<raw.capacity().saturating_add(raw.len()){return Err(LIMIT.into());}
        self.free=available;
        if let Some(other)=self.doc.assets.get(&key).or_else(||self.pending.0.get(&key)){
            if other.len()!=raw.len(){return Err(BAD_EXT.into());}
            for (a,b) in raw.chunks(256<<10).zip(other.chunks(256<<10)){
                self.ctx.checkpoint()?;
                if a!=b{return Err(BAD_EXT.into());}
            }
        }else{
            self.free-=raw.len();
            self.pending.0.insert(key,raw.into());
        }
        l.metadata.insert(field,format!("\"{digest}\"").into());
        Ok(())
    }

    pub(super) fn positioned(&mut self,data:&[u8],l:&mut Layer,at:[i32;2])->Result<bitmap::Stats>{
        let size=self.doc.dimensions();
        if at.into_iter().any(|x|x.unsigned_abs()>30_000_000){return Err(ORA.into());}
        let mut raw=Vec::new();
        let stats=bitmap::decode_layer(Cursor::new(data),l,at,size,&mut self.free,self.ctx,
            &mut |x,y,row,free|capture(&mut raw,size,x,y,row,free))?;
        self.store_exterior(l,raw)?;
        Ok(stats)
    }

    pub(super) fn store_exterior(&mut self,l:&mut Layer,raw:Vec<u8>)->Result<()>{
        if !raw.is_empty(){
            self.free+=raw.len()*3;
            let digest=hash(&raw,self.ctx)?;
            self.stage(l,"pixels",raw,digest)?;
        }
        Ok(())
    }
}
