//! Compressed pattern tiles shared by MDS 1, private MDS 2 attachments
//! and JSON presets. Decode a row at a time, including the zlib trailer.
use super::*;
use flate2::{Decompress,FlushDecompress,Status};
use std::collections::BTreeMap;

pub const INDEX:&str="mds1.patterns";
pub const MAX_8:usize=(64<<20)+65536;
pub const MAX_16:usize=MAX_8*2;
pub const MAX_JSON:usize=MAX_16.div_ceil(3)*4+65536;
pub type Index=BTreeMap<usize,Size>;
const BAD:&str="图案数据不完整，或与图案尺寸和位深不符";

#[derive(Clone,Copy,Debug,PartialEq,Eq,Deserialize,Serialize)]
#[serde(deny_unknown_fields)]
pub struct Size{pub width:u32,pub height:u32,pub depth:u8}
impl Size{
    pub fn check(self)->Result<()>{
        if self.width.max(self.height)>16384||self.width==0||self.height==0||
            self.width*self.height>16*1024*1024||!matches!(self.depth,8|16){return Err(BAD.into());}
        Ok(())
    }
    pub fn limit(self)->usize{if self.depth==16{MAX_16}else{MAX_8}}
    pub fn bytes(self)->usize{
        (self.width as usize).saturating_mul(self.height as usize).saturating_mul(self.depth as usize/2)
    }
    pub(crate) fn of(tile:&Swatch)->Self{
        Self{width:tile.width,height:tile.height,depth:tile.depth.unwrap_or(8)}
    }
    /// Check length, compression and checksum without allocating RGBA pages.
    pub fn verify(self,bytes:&[u8],w:&mut Work<'_>)->Result<()>{
        self.rows(bytes,w,|_,_|{})
    }
    pub(crate) fn rows(self,bytes:&[u8],w:&mut Work<'_>,mut consume:impl FnMut(u32,&[u8]))->Result<()>{
        self.check()?;
        if !(6..=self.limit()).contains(&bytes.len()){return Err(BAD.into());}
        let stride=self.width as usize*(self.depth as usize/2);
        w.reserve(256*1024+stride)?;
        let mut row=vec![0u8;stride];
        let mut z=Decompress::new(true);
        let mut y=0;
        let mut pos=0;
        let mut overflow=[0];
        loop{
            w.checkpoint()?;
            let at=z.total_in()as usize;
            let produced=z.total_out();
            let end=bytes.len().min(at+65536);
            let target=if y<self.height{&mut row[pos..]}else{&mut overflow[..]};
            let status=z.decompress(&bytes[at..end],target,FlushDecompress::None).map_err(|_|BAD)?;
            let n=(z.total_out()-produced)as usize;
            if y==self.height&&n!=0{return Err(BAD.into());}
            pos+=n;
            if pos==stride{
                consume(y,&row);
                y+=1;pos=0;
            }
            if status==Status::StreamEnd{
                if y!=self.height||pos!=0||z.total_in()!=bytes.len()as u64{return Err(BAD.into());}
                return Ok(());
            }
            if n==0&&z.total_in()==at as u64{return Err(BAD.into());}
        }
    }
}

/// Keep the provenance of previously embedded patterns separately from
/// layer recipes. Replacing a fill must not mutate another layer's source.
pub fn index(doc:&Document)->Result<Index>{
    let Some(raw)=doc.metadata.get(INDEX)else{return Ok(Index::new());};
    if raw.len()>192*1024{return Err(BAD.into());}
    let index:Index=serde_json::from_str(raw).map_err(|_|BAD)?;
    if index.len()>2048{return Err(BAD.into());}
    for (&id,size) in &index{
        size.check()?;
        if id>=2048||!doc.assets.contains_key(&format!("mds1.asset.{id}")){return Err(BAD.into());}
    }
    Ok(index)
}
