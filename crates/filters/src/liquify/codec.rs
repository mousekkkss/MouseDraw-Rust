//! Compatible with the v1 mesh container. Each inverse axis uses four
//! little-endian byte planes of fixed-point horizontal differences. Freeze
//! samples form a ninth plane. Validate the full zlib stream including its
//! checksum and reject both short output and trailing payloads.
use super::*;
use base64::{Engine,engine::general_purpose::STANDARD};
use flate2::{Compression,bufread::ZlibDecoder,write::ZlibEncoder};
use std::io::{Read,Write};
const UNIT:i32=1<<23;

impl Packed{
    pub(super) fn validate(&self)->Result<(),String>{
        if self.v!=1||!(2..=1537).contains(&self.cols)||!(2..=1537).contains(&self.rows){return Err(INVALID.into())}
        let n=self.rows*self.cols;
        if n>MAX_NODES||self.packed.len()<12||self.packed.len()>(n*9+65536).div_ceil(3)*4{return Err(INVALID.into())}
        Ok(())
    }
    pub(super) fn decode(&self)->Result<Grid,String>{
        self.validate()?;
        let n=self.cols*self.rows;
        let bytes=STANDARD.decode(self.packed.as_bytes()).map_err(|_|INVALID)?;
        if bytes.len()<8{return Err(INVALID.into())}
        let mut stream=ZlibDecoder::new(&bytes[..]);
        let mut data=Vec::with_capacity(n*9+1);
        Read::by_ref(&mut stream).take((n*9+1)as u64).read_to_end(&mut data).map_err(|_|INVALID)?;
        if data.len()!=n*9||stream.total_in()!=bytes.len()as u64{return Err(INVALID.into())}
        let (mut a,mut b)=(1u32,0u32);
        for part in data.chunks(4096){
            for byte in part{a+=u32::from(*byte);b+=a;}
            a%=65521;b%=65521;
        }
        if bytes[bytes.len()-4..]!=(a|(b<<16)).to_be_bytes(){return Err(INVALID.into())}
        let mut grid=Grid::new(self.cols,self.rows)?;
        for y in 0..self.rows{
            let mut carry=[0i32;2];
            for x in 0..self.cols{
                let i=y*self.cols+x;
                let mut p=Node{uv:[0.;2],frozen:data[8*n+i]};
                for (c,previous)in carry.iter_mut().enumerate(){
                    let delta=i32::from_le_bytes([0,1,2,3].map(|b|data[(4*c+b)*n+i]));
                    let v=previous.checked_add(delta).filter(|v|(-2*UNIT..=2*UNIT).contains(v)).ok_or(INVALID)?;
                    p.uv[c]=v as f32/UNIT as f32;*previous=v;
                }
                grid.set(x,y,p);
            }
        }
        Ok(grid)
    }
    fn encode(grid:&Grid,quality:Quality,edge:Edge)->Result<Self,String>{
        let [cols,rows]=grid.shape();let n=cols*rows;
        let mut raw=vec![0u8;n*9];
        for y in 0..rows{
            let mut carry=[0;2];
            for x in 0..cols{
                let i=y*cols+x;let node=grid.node(x,y);
                raw[8*n+i]=node.frozen;
                for (c,previous)in carry.iter_mut().enumerate(){
                    let p=node.uv[c];
                    if !p.is_finite()||p.abs()>2.{return Err(INVALID.into())}
                    let value=(p as f64*UNIT as f64+0.5).floor()as i32;
                    for (b,byte)in (value-*previous).to_le_bytes().into_iter().enumerate(){raw[(4*c+b)*n+i]=byte;}
                    *previous=value;
                }
            }
        }
        let mut z=ZlibEncoder::new(Vec::new(),Compression::new(4));
        z.write_all(&raw).map_err(|_|INVALID)?;
        let bytes=z.finish().map_err(|_|INVALID)?;
        let packed=STANDARD.encode(bytes).into();
        Ok(Self{v:1,cols,rows,packed,quality,edge})
    }
}
impl Liquify{
    pub(crate) fn seal(&self)->Result<Self,String>{
        let Some(g)=self.grid()else{return Ok(self.clone())};
        let p=Packed::encode(g,self.quality,self.edge)?;
        Ok(Self{source:Source::Encoded(p),quality:self.quality,edge:self.edge})
    }
}
impl Serialize for Liquify{
    fn serialize<S:serde::Serializer>(&self,serializer:S)->Result<S::Ok,S::Error>{
        let wire=match &self.source{
            Source::Encoded(p)=>Packed{quality:self.quality,edge:self.edge,..p.clone()},
            Source::Live(g)=>Packed::encode(g,self.quality,self.edge).map_err(serde::ser::Error::custom)?,
        };
        wire.serialize(serializer)
    }
}
impl<'de> Deserialize<'de> for Liquify{
    fn deserialize<D:serde::Deserializer<'de>>(de:D)->Result<Self,D::Error>{
        let wire=Packed::deserialize(de)?;wire.validate().map_err(serde::de::Error::custom)?;
        Ok(Self{quality:wire.quality,edge:wire.edge,source:Source::Encoded(wire)})
    }
}
