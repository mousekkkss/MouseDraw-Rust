use super::*;
use std::io::{BufReader,BufWriter,SeekFrom};

pub(super) struct Input<R>{
    pub inner:BufReader<R>,
    pub pos:u64,
    pub limit:u64,
}
impl<R:Read+Seek> Input<R>{
    pub fn new(mut source:R)->Res<Self>{
        let limit=source.seek(SeekFrom::End(0))?;
        source.rewind()?;
        Ok(Self{inner:BufReader::with_capacity(64<<10,source),pos:0,limit})
    }
    pub fn remaining(&self)->u64{self.limit-self.pos}
    pub fn end(&self,len:u64)->Res<u64>{
        self.pos.checked_add(len).filter(|&end|end<=self.limit).ok_or_else(||BAD.into())
    }
    pub fn goto(&mut self,pos:u64)->Res<()>{
        if pos>self.limit{return Err(BAD.into());}
        if self.pos!=pos{self.inner.seek(SeekFrom::Start(pos))?;self.pos=pos;}
        Ok(())
    }
    pub fn skip(&mut self,len:u64)->Res<()>{self.goto(self.end(len)?)}
    pub fn exact(&mut self,out:&mut [u8])->Res<()>{
        self.pos=self.end(out.len() as u64)?;
        self.inner.read_exact(out)?;
        Ok(())
    }
    pub fn array<const N:usize>(&mut self)->Res<[u8;N]>{
        let mut out=[0;N];self.exact(&mut out)?; Ok(out)
    }
    pub fn bytes(&mut self,len:usize)->Res<Vec<u8>>{
        self.end(len as u64)?;
        let mut result=vec![0;len];
        self.exact(&mut result)?;
        Ok(result)
    }
    pub fn u8(&mut self)->Res<u8>{Ok(self.array::<1>()?[0])}
    pub fn u16(&mut self)->Res<u16>{Ok(u16::from_be_bytes(self.array()?))}
    pub fn u32(&mut self)->Res<u32>{Ok(u32::from_be_bytes(self.array()?))}
    pub fn size(&mut self,long:bool)->Res<u64>{
        if long{Ok(u64::from_be_bytes(self.array()?))}else{Ok(self.u32()? as u64)}
    }
    pub fn bounds(&mut self)->Res<Bounds>{
        Bounds::from_edges([self.u32()? as i32,self.u32()? as i32,self.u32()? as i32,self.u32()? as i32])
    }
    pub fn unicode(&mut self)->Res<String>{
        let n=self.u32()? as usize;
        if n>16384||self.remaining()<2*n as u64{return Err(BAD.into());}
        let mut chars=Vec::with_capacity(n);
        for _ in 0..n{chars.push(self.u16()?);}
        Ok(String::from_utf16_lossy(&chars).trim_end_matches('\0').into())
    }
    pub fn pascal(&mut self,align:u64)->Res<String>{
        Ok(String::from_utf8_lossy(&self.pascal_bytes(align)?).into_owned())
    }
    pub fn pascal_bytes(&mut self,align:u64)->Res<Vec<u8>>{
        let n=self.u8()? as usize;
        let b=self.bytes(n)?;
        self.skip(padding(n as u64+1,align))?;
        Ok(b)
    }
    pub fn section<T>(&mut self,len:u64,align:u64,f:impl FnOnce(&mut Self)->Res<T>)->Res<T>{
        let saved=self.limit;
        self.limit=self.end(len)?;
        let end=self.limit;
        let out=f(self)?;
        self.limit=saved;
        self.goto(end)?;
        self.skip(padding(len,align))?;
        Ok(out)
    }
    pub fn tag(&mut self,large:bool)->Res<([u8;4],u64)>{
        let sig=self.array::<4>()?;
        if !matches!(&sig,b"8BIM"|b"8B64"){return Err(BAD.into());}
        let key=self.array()?;
        let size=self.size(sig==*b"8B64"||large&&long_tag(&key))?;
        self.end(size)?;
        Ok((key,size))
    }
}

pub(super) fn padding(length:u64,align:u64)->u64{(align-length%align)%align}
pub(super) struct Output<W:Write>{pub inner:BufWriter<W>}
impl<W:Write+Seek> Output<W>{
    pub fn new(mut w:W)->Res<Self>{
        if w.seek(SeekFrom::End(0))?!=0{return Err("请先创建空的 PSD 临时文件".into());}
        Ok(Self{inner:BufWriter::with_capacity(64<<10,w)})
    }
    pub fn pos(&mut self)->Res<u64>{Ok(self.inner.stream_position()?)}
    pub fn goto(&mut self,pos:u64)->Res<()>{self.inner.seek(SeekFrom::Start(pos))?;Ok(())}
    pub fn put(&mut self,data:&[u8])->Res<()>{self.inner.write_all(data)?;Ok(())}
    pub fn u8(&mut self,n:u8)->Res<()>{self.put(&[n])}
    pub fn u16(&mut self,n:u16)->Res<()>{self.put(&n.to_be_bytes())}
    pub fn u32(&mut self,n:u32)->Res<()>{self.put(&n.to_be_bytes())}
    pub fn size(&mut self,n:u64,long:bool)->Res<()>{
        if long{self.put(&n.to_be_bytes())}else{self.u32(u32::try_from(n).map_err(|_|HUGE)?)}
    }
    pub fn patch(&mut self,at:u64,len:u64,long:bool)->Res<()>{
        let pos=self.pos()?;
        self.goto(at)?;self.size(len,long)?;self.goto(pos)
    }
    pub fn bounds(&mut self,b:Bounds)->Res<()>{
        for n in b.edges(){self.u32(n as u32)?;}Ok(())
    }
    pub fn pad(&mut self,n:u64,align:u64)->Res<()>{
        self.put(&[0;4][..padding(n,align) as usize])
    }
    pub fn pascal(&mut self,s:&str,align:u64)->Res<()>{
        let short:Vec<_>=s.chars().take(255).map(|c|if c.is_ascii_graphic()||c==' '{c as u8}else{b'_'}).collect();
        self.u8(short.len() as u8)?;
        self.put(&short)?;
        self.pad(short.len() as u64+1,align)
    }
    pub fn section(&mut self,long:bool,align:u64,f:impl FnOnce(&mut Self)->Res<()>)->Res<()>{
        let start=self.pos()?;
        self.size(0,long)?;
        f(self)?;
        let n=self.pos()?.checked_sub(start+if long{8}else{4}).ok_or(BAD)?;
        self.patch(start,n,long)?;
        self.pad(n,align)
    }
    pub fn tag(&mut self,key:&[u8;4],data:&[u8],large:bool,align:u64)->Res<()>{
        self.put(b"8BIM")?;
        self.put(key)?;
        // Photoshop layer-level readers walk directly to the end of
        // the declared block. Include the optional even-byte pad there.
        // Global tagged sections use external four-byte alignment.
        let n=data.len() as u64;
        let inclusive=if align==2{n+padding(n,align)}else{n};
        self.size(inclusive,large&&long_tag(key))?;
        self.put(data)?;
        self.pad(data.len() as u64,align)
    }
    pub fn resource(&mut self,key:u16,data:&[u8])->Res<()>{
        self.put(b"8BIM")?;
        self.u16(key)?;
        self.u16(0)?;
        self.size(data.len() as u64,false)?;
        self.put(data)?;
        self.pad(data.len() as u64,2)
    }
}
pub(super) fn unicode(s:&str,out:&mut Vec<u8>)->Res<()>{
    let len=s.encode_utf16().count();
    if len>16384{return Err("PSD 名称过长".into());}
    out.extend_from_slice(&(len as u32).to_be_bytes());
    for n in s.encode_utf16(){out.extend_from_slice(&n.to_be_bytes());}
    Ok(())
}
