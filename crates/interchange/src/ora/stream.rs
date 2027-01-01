//! A normal OpenRaster layer is a sequential PNG. Feed the bounded ZIP
//! stream straight into the row decoder. The archive remains immutable and
//! no temporary copy of a potentially sensitive layer is created.
use super::*;
use std::io;

const BUFFER:usize=32<<10;
const PNG:&[u8;8]=b"\x89PNG\r\n\x1a\n";
#[cfg(test)]
mod tests;

/// ZipFile checks its CRC at EOF. A PNG decoder may finish earlier or
/// read ahead, so the outer stream must account for *all* member bytes.
struct Checked<'a,R>{
    input:R,ctx:&'a Context,length:u64,read:u64,hash:Option<Sha256>,
}
impl<'a,R:Read> Checked<'a,R>{
    fn new(input:R,ctx:&'a Context,length:u64,hash:bool)->Self{
        Self{input,ctx,length,read:0,hash:hash.then(Sha256::new)}
    }
    fn finish(mut self,expected:Option<&str>)->Result<()>{
        let mut scratch=[0;BUFFER];
        while self.read(&mut scratch).map_err(err)?!=0{}
        if self.read!=self.length{return Err(ORA.into());}
        if let Some(checksum)=expected{
            let actual=self.hash.ok_or(BAD_EXT)?.finalize();
            if checksum!=format!("{actual:x}"){return Err(BAD_EXT.into());}
        }
        self.ctx.checkpoint()
    }
}
impl<R:Read> Read for Checked<'_,R>{
    fn read(&mut self,out:&mut [u8])->io::Result<usize>{
        if out.is_empty(){return Ok(0);}
        if self.ctx.cancelled(){return Err(io::Error::other("已取消图层读取"));}
        let count=out.len().min(BUFFER);
        let n=self.input.read(&mut out[..count])?;
        if n as u64>self.length-self.read{return Err(io::Error::other(ORA));}
        if let Some(hash)=self.hash.as_mut(){hash.update(&out[..n]);}
        self.read+=n as u64;
        Ok(n)
    }
}
impl<R:Read> Seek for Checked<'_,R>{
    // png 0.18 uses Seek for random frame access. A normal image needs
    // only monotone reads. Never seek past unchecked or unhashed data.
    fn seek(&mut self,at:SeekFrom)->io::Result<u64>{
        let target=match at{
            SeekFrom::Start(v)=>Some(v),
            SeekFrom::Current(n)=>self.read.checked_add_signed(n),
            SeekFrom::End(n)=>self.length.checked_add_signed(n),
        }.filter(|&at|at>=self.read&&at<=self.length).ok_or_else(||io::Error::other(ORA))?;
        if target!=self.read{
            let mut buffer=[0;8192];
            while self.read<target{
                let n=(target-self.read).min(buffer.len()as u64)as usize;
                self.read_exact(&mut buffer[..n])?;
            }
        }
        Ok(target)
    }
}

fn member<'a,R:Read+Seek>(zip:&'a mut ZipArchive<R>,key:&str,total:&mut u64)
    ->Result<(impl Read+'a+use<'a,R>,u64)>{
    if !safe(key){return Err(ORA.into());}
    let file=zip.by_name(key).map_err(|_|ORA)?;
    if !file.is_file(){return Err(ORA.into());}
    let n=file.size();
    // A small canvas does not bound member bytes: ancillary chunks or a
    // repeated reference may be much larger than the image.
    *total=total.checked_sub(n).ok_or(LIMIT)?;
    Ok((file,n))
}

impl<R:Read+Seek> Reader<'_,R>{
    pub(super) fn check_visible(&mut self,src:&str,expected:&str)->Result<()>{
        if expected.len()!=64{return Err(BAD_EXT.into());}
        let (input,n)=member(&mut self.zip,src,&mut self.total)?;
        Checked::new(input,self.ctx,n,true).finish(Some(expected))
    }

    pub(super) fn raster(&mut self,src:&str,l:&mut Layer,at:[i32;2],mask:bool,hash:Option<&str>)
        ->Result<bitmap::Stats>{
        let size=self.doc.dimensions();
        let positioned=!mask&&self.id!=0;
        if at.into_iter().any(|p|p.unsigned_abs()>30_000_000){return Err(ORA.into());}
        let mut raw=Vec::new();
        let stats={
            let (mut input,n)=member(&mut self.zip,src,&mut self.total)?;
            if n<33{return Err(ORA.into());}
            let mut head=[0;25];
            input.read_exact(&mut head).map_err(err)?;
            if !head.starts_with(PNG)||&head[12..16]!=b"IHDR"{return Err(ORA.into());}
            let w=u32::from_be_bytes(head[16..20].try_into().map_err(|_|ORA)?);
            let h=u32::from_be_bytes(head[20..24].try_into().map_err(|_|ORA)?);
            safe_size([w,h])?;
            if mask&&[w,h]!=size{return Err(BAD_EXT.into());}
            let bpp=if head[24]==16{8}else{4};
            let work=u64::from(w)*u64::from(h)*bpp;
            self.total=self.total.checked_sub(work).ok_or(LIMIT)?;
            let stream=Checked::new(Cursor::new(head).chain(input),self.ctx,n,hash.is_some());
            let mut source=BufReader::with_capacity(BUFFER,stream);
            self.free=self.free.checked_sub(BUFFER).ok_or(LIMIT)?;
            let stats=if positioned{
                bitmap::png_layer(&mut source,l,at,size,&mut self.free,self.ctx,
                    Some(&mut |x,y,row,free|edges::capture(&mut raw,size,x,y,row,free)))?
            }else{
                bitmap::png_layer(&mut source,l,at,size,&mut self.free,self.ctx,None)?
            };
            if stats.is_some(){source.into_inner().finish(hash)?;}
            self.free+=BUFFER;
            stats
        };
        if let Some(stats)=stats{
            if !positioned&&stats.size!=size{return Err(ORA.into());}
            self.store_exterior(l,raw)?;
            return Ok(stats);
        }
        // Interlacing, APNG or EXIF orientation needs a genuine seekable
        // source. Reopen this one member and charge its exact allocation.
        self.ctx.checkpoint()?;
        let data=bytes(&mut self.zip,src,self.free/2,self.ctx)?;
        self.total=self.total.checked_sub(data.len()as u64).ok_or(LIMIT)?;
        confirm(&data,hash)?;
        self.free=self.free.checked_sub(data.capacity()).ok_or(LIMIT)?;
        let stats=if positioned{
            self.positioned(&data,l,at)?
        }else{
            let stats=bitmap::decode(Cursor::new(data.as_slice()),l,at,Some(size),&mut self.free,self.ctx,false)?;
            if stats.size!=size{return Err(ORA.into());}
            stats
        };
        self.free+=data.capacity();
        Ok(stats)
    }
}
