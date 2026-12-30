//! Bounded TIFF 6 IFD reads. The first pass has already validated the
//! directory chain. Follow only the offsets needed by this page.
use super::*;
use std::collections::BTreeMap;

#[derive(Clone,Copy)]
struct Field{offset:u64,n:usize,bytes:usize}
struct Directory<'a,R>{
    source:&'a mut R,
    fields:BTreeMap<u16,Field>,
    little:bool,
    ctx:&'a Context,
}
fn short(data:&[u8],little:bool)->u16{
    let bytes=[data[0],data[1]];
    if little{u16::from_le_bytes(bytes)}else{u16::from_be_bytes(bytes)}
}
fn long(data:&[u8],little:bool)->u32{
    let bytes=[data[0],data[1],data[2],data[3]];
    if little{u32::from_le_bytes(bytes)}else{u32::from_be_bytes(bytes)}
}
impl<'a,R:Read+Seek> Directory<'a,R>{
    fn open(source:&'a mut R,tag:[u8;8],len:u64,ctx:&'a Context)->Result<Self>{
        let little=tag[0]==b'I';
        let at=u64::from(long(&tag[4..],little));
        source.seek(SeekFrom::Start(at)).map_err(err)?;
        let mut count=[0;2];
        source.read_exact(&mut count).map_err(err)?;
        let count=short(&count,little) as usize;
        if !(1..=4096).contains(&count){return Err(TIFF.into());}
        let mut fields=BTreeMap::new();
        for i in 0..count{
            let mut data=[0;12];
            source.read_exact(&mut data).map_err(err)?;
            let id=short(&data,little);
            if !matches!(id,256|257|258|259|262|266|273|274|277|278|279|284|317|320|322|323|324|325|338|339){
                continue;
            }
            let bytes=match short(&data[2..],little){1=>1,3=>2,4=>4,_=>return Err(TIFF.into())};
            let n=long(&data[4..],little) as usize;
            if n==0||n>1_048_576{return Err(TIFF.into());}
            let offset=if n*bytes<=4{at+10+i as u64*12}else{u64::from(long(&data[8..],little))};
            if offset<8||offset+(n*bytes) as u64>len||fields.insert(id,Field{offset,n,bytes}).is_some(){
                return Err(TIFF.into());
            }
        }
        Ok(Self{source,fields,little,ctx})
    }
    fn values(&mut self,tag:u16,max:usize)->Result<Vec<u32>>{
        let Some(&Field{offset,n,bytes})=self.fields.get(&tag)else{return Ok(vec![]);};
        if n>max{return Err(TIFF.into());}
        self.source.seek(SeekFrom::Start(offset)).map_err(err)?;
        let mut out=Vec::with_capacity(n);
        let mut block=[0;4096];
        while out.len()<n{
            self.ctx.checkpoint()?;
            let length=((n-out.len())*bytes).min(block.len());
            self.source.read_exact(&mut block[..length]).map_err(err)?;
            for data in block[..length].chunks_exact(bytes){
                out.push(match bytes{
                    1=>u32::from(data[0]),
                    2=>u32::from(short(data,self.little)),
                    _=>long(data,self.little),
                });
            }
        }
        Ok(out)
    }
    fn scalar(&mut self,tag:u16,default:u32)->Result<u32>{
        Ok(self.values(tag,1)?.first().copied().unwrap_or(default))
    }
    fn uniform(&mut self,tag:u16,samples:usize,default:u32)->Result<u32>{
        let values=self.values(tag,samples)?;
        let value=values.first().copied().unwrap_or(default);
        if values.len()>1&&(values.len()!=samples||values.iter().any(|&n|n!=value)){
            return Err(UNSUPPORTED.into());
        }
        Ok(value)
    }
}

pub(super) fn layout(
    source:&mut (impl Read+Seek),tag:[u8;8],len:u64,free:&mut usize,ctx:&Context
)->Result<Plan>{
    let mut d=Directory::open(source,tag,len,ctx)?;
    let size=[d.scalar(256,0)?,d.scalar(257,0)?];
    safe_size(size)?;
    let [w,h]=size;
    let photo=d.scalar(262,1)?;
    if photo>3{return Err(UNSUPPORTED.into());}
    let base=if photo==2{3}else{1};
    let samples=d.scalar(277,base)? as usize;
    if !(base as usize..=16).contains(&samples){return Err(UNSUPPORTED.into());}
    let bits=d.uniform(258,samples,1)? as usize;
    let kind=d.uniform(339,samples,1)?;
    let floating=kind==3;
    if !matches!((kind,bits),(1,1|2|4|8|10|12|14|16)|(3,32))||floating&&photo==3{
        return Err(UNSUPPORTED.into());
    }
    let layout=d.scalar(284,1)?;
    let fill=d.scalar(266,1)?;
    let orientation=d.scalar(274,1)?;
    let predictor=d.scalar(317,1)?;
    let compression=d.scalar(259,1)?;
    if !matches!(layout,1|2)||!matches!(fill,1|2)||!(1..=8).contains(&orientation)
        ||!matches!(predictor,1..=3)||predictor==2&&floating||predictor==3&&!floating
        ||!matches!(compression,1|5|8|32773|32946){return Err(UNSUPPORTED.into());}
    let extra=d.values(338,samples-base as usize)?;
    let mut alpha=None;
    let mut associated=false;
    for (i,v) in extra.iter().copied().enumerate(){
        match v{
            0=>{}
            1|2 if alpha.is_none()=>{alpha=Some(base as usize+i);associated=v==1;}
            _=>return Err(UNSUPPORTED.into()),
        }
    }
    if extra.is_empty()&&samples==base as usize+1{alpha=Some(base as usize);}
    let ignored=samples>base as usize+usize::from(alpha.is_some());
    let palette=if photo==3{
        let n=3usize<<bits;
        charge(free,n*4)?;
        let colors=d.values(320,n)?;
        if colors.len()!=n||colors.iter().any(|&v|v>65535){return Err(TIFF.into());}
        colors
    }else{vec![]};
    let tiled=d.fields.contains_key(&324);
    if tiled&&(d.fields.contains_key(&273)||d.fields.contains_key(&279)){return Err(TIFF.into());}
    let block=if tiled{[d.scalar(322,0)?,d.scalar(323,0)?]}else{[w,d.scalar(278,h)?.min(h)]};
    let [tw,th]=block;
    if tw==0||th==0||tw>65536||th>65536{return Err(TIFF.into());}
    let across=w.div_ceil(tw);
    let down=h.div_ceil(th);
    let pieces=(across as usize).checked_mul(down as usize).ok_or(LIMIT)?;
    let planes=if layout==2{samples}else{1};
    let count=pieces.checked_mul(planes).ok_or(LIMIT)?;
    if count>1_048_576{return Err(LIMIT.into());}
    let padded=u64::from(tw)*u64::from(th)*pieces as u64;
    let area=u64::from(w)*u64::from(h);
    if padded>(area*4).max(1<<22){return Err(LIMIT.into());}
    charge(free,count*8)?;
    let offsets=d.values(if tiled{324}else{273},count)?;
    let lengths=d.values(if tiled{325}else{279},count)?;
    if offsets.len()!=count||lengths.len()!=count{return Err(TIFF.into());}
    let pitch=(tw as usize*(samples/planes)*bits).div_ceil(8);
    let mut total=0u64;
    let mut total_packed=0u64;
    for (i,(&offset,&bytes)) in offsets.iter().zip(&lengths).enumerate(){
        if i%4096==0{ctx.checkpoint()?;}
        if offset<8||bytes==0||u64::from(offset)+u64::from(bytes)>len{return Err(TIFF.into());}
        let y=(i%pieces)/across as usize*th as usize;
        let rows=if tiled{th as usize}else{(th as usize).min(h as usize-y)};
        let expanded=pitch as u64*rows as u64;
        if compression==1&&u64::from(bytes)<expanded{return Err(TIFF.into());}
        total=total.checked_add(expanded).ok_or(LIMIT)?;
        total_packed+=u64::from(bytes);
    }
    if total>(8u64<<30)||total_packed>(len.saturating_mul(4)).min(8u64<<30){return Err(LIMIT.into());}
    Ok(Plan{size,photo,bits,samples,planes,little:d.little,orientation,predictor,
        compression,alpha,associated,floating,ignored,reverse:fill==2,palette,block,
        tiled,across,pieces,pitch,offsets,lengths})
}
