//! Planar CLIP image and mask tiles. Offsets apply in document pixels, not
//! multiples of a block. Never ask an inflater for an unbounded output.
use super::*;
use flate2::{Decompress,FlushDecompress,Status};
use mousedraw_canvas::{Color,EDGE,PIXELS,Tile,tiles};

const SCREEN:&str="CLIP 图层的画面描述或外部图块索引不可用";
const FORMAT:&str="CLIP 图层像素格式不支持";
const PACKET:&str="CLIP 图块的位置、长度或校验不正确";
const PIX:usize=256*256;
const WHITE:Color=[65535;4];

fn be(bytes:&[u8],i:usize)->Result<usize>{
    Ok(u32::from_be_bytes(bytes.get(i..i+4).ok_or(PACKET)?.try_into().map_err(|_|PACKET)?) as usize)
}
fn tag(raw:&[u8],at:usize,name:&[u8])->Result<()>{
    if be(raw,at)?!=name.len(){return Err(PACKET.into());}
    let text=raw.get(at+4..at+4+name.len()*2).ok_or(PACKET)?;
    if !text.chunks_exact(2).zip(name).all(|(pair,&v)|pair==[0,v]){return Err(PACKET.into());}
    Ok(())
}

#[derive(Clone,Copy,PartialEq,Eq)]
enum Kind{Rgba,Gray,Bitonal,Alpha}
impl Kind{
    fn length(self)->usize{
        match self{Self::Rgba=>PIX*5,Self::Gray=>PIX*2,Self::Bitonal=>PIX/4,Self::Alpha=>PIX}
    }
    fn sample(self,raw:&[u8],at:usize)->Color{
        let bit=|offset:usize|if raw[offset+at/8]&(128>>(at%8))!=0{65535}else{0};
        let value=|offset:usize|u16::from(raw[offset])*257;
        match self{
            Self::Rgba=>{
                let k=PIX+at*4;
                [value(k+2),value(k+1),value(k),value(at)]
            }
            Self::Gray=>{let v=value(PIX+at);[v,v,v,value(at)]}
            Self::Bitonal=>{let v=bit(PIX/8);[v,v,v,bit(0)]}
            Self::Alpha=>[0,0,0,if raw.len()==PIX/8{bit(0)}else{value(at)}],
        }
    }
}
pub(super) struct Screen{
    size:[u32;2],
    columns:usize,
    kind:Kind,
    pub(super) opaque:bool,
    lengths:Vec<u32>,
    key:Option<Key>,
}
impl Screen{
    pub(super) fn parse(meta:&[u8],reference:&[u8],work:&mut Budget<'_>)->Result<Self>{
        if !(194..=270000).contains(&meta.len()){return Err(SCREEN.into());}
        let key=if reference.is_empty(){None}else{
            if !valid_key(reference){return Err(SCREEN.into());}
            Some(reference.try_into().map_err(|_|SCREEN)?)
        };
        let a=be(meta,0)?;
        let b=a.checked_add(be(meta,4)?).ok_or(SCREEN)?;
        let c=b.checked_add(be(meta,8)?).ok_or(SCREEN)?;
        let bytes=be(meta,12)?;
        if a!=16||b>meta.len()||b<118||c<b+42||c.checked_add(bytes)!=Some(meta.len()){return Err(SCREEN.into());}
        tag(meta,a,b"Parameter")?;
        tag(meta,b,b"InitColor")?;
        tag(meta,c,b"BlockSize")?;
        let size=[be(meta,a+22)? as u32,be(meta,a+26)? as u32];
        safe_size(size)?;
        let columns=be(meta,a+30)?;
        let rows=be(meta,a+34)?;
        if !(1..=256).contains(&rows)||!(1..=256).contains(&columns)
            ||size[0] as usize>columns*256||size[1] as usize>rows*256{return Err(SCREEN.into());}
        let count=columns*rows;
        if be(meta,c+26)?!=count||bytes!=34+4*count{return Err(SCREEN.into());}
        let kind=match (be(meta,a+38)?,be(meta,a+46)?,be(meta,a+50)?){
            (33,4,5)=>Kind::Rgba,(17,1,2)=>Kind::Gray,
            (17,1,1)=>Kind::Bitonal,(1,0,1)=>Kind::Alpha,
            _=>return Err(FORMAT.into()),
        };
        work.claim(256+count*4)?;
        let mut lengths=Vec::with_capacity(count);
        for i in 0..count{
            let length=be(meta,c+34+i*4)?;
            if length>1<<20||length!=0&&length<104{return Err(PACKET.into());}
            lengths.push(length as u32);
        }
        Ok(Self{size,columns,kind,opaque:be(meta,b+26)?!=0,lengths,key})
    }
    pub(super) fn occupied(&self)->bool{self.opaque||self.lengths.iter().any(|&n|n>104)}
}

pub(super) fn fill(pixels:&mut Tiles,size:[u32;2],color:Color,work:&mut Budget<'_>)->Result<()>{
    if color==[0;4]{return Ok(());}
    let [w,h]=size;
    let count=w.div_ceil(EDGE) as usize*h.div_ceil(EDGE) as usize;
    work.claim(count.checked_mul(tiles::BYTES+512).ok_or(LIMIT)?)?;
    let full=Arc::new(Tile::from_pixels(vec![color;PIXELS]).ok_or(SCREEN)?);
    for y in (0..h).step_by(tiles::SIDE){
        work.ctx.checkpoint()?;
        for x in (0..w).step_by(tiles::SIDE){
            if x+EDGE<=w&&y+EDGE<=h{pixels.set(tiles::coord(x,y),Some(full.clone()));}
            else{
                for j in y..h.min(y+EDGE){pixels.row_mut(x,j,w).fill(color);}
            }
        }
    }
    Ok(())
}

fn unpack(data:&[u8],raw:&mut Vec<u8>,length:usize)->Result<()>{
    raw.resize(length+1,0);
    let mut decoder=Decompress::new(true);
    let status=decoder.decompress(data,raw,FlushDecompress::Finish).map_err(|_|PACKET)?;
    if status!=Status::StreamEnd||decoder.total_in()!=data.len() as u64||decoder.total_out()!=length as u64{
        return Err(PACKET.into());
    }
    raw.truncate(length);
    Ok(())
}

struct Dest<'a>{
    pixels:&'a mut Tiles,
    size:[u32;2],
    origin:[i32;2],
    background:Color,
    exterior:bool,
}
impl Dest<'_>{
    fn write(&mut self,screen:&Screen,index:usize,raw:&[u8],work:&mut Budget<'_>)->Result<()>{
        let [sx,sy]=[(index%screen.columns)*256,(index/screen.columns)*256];
        let width=(screen.size[0] as usize).saturating_sub(sx).min(256);
        let height=(screen.size[1] as usize).saturating_sub(sy).min(256);
        let [left,top]=[self.origin[0]+sx as i32,self.origin[1]+sy as i32];
        let [w,h]=self.size;
        let mut values=[[0;4];tiles::SIDE];
        let mut source_row=0;
        while source_row<height{
            let y=top+source_row as i32;
            let row=source_row*256;
            source_row+=1;
            let (begin,end)=if y>=0&&y<h as i32{
                ((-left).max(0) as usize,width.min((w as i32-left).max(0) as usize))
            }else{(width,width)};
            if !self.exterior&&screen.kind!=Kind::Alpha&&(begin>0||end<width){
                self.exterior=(0..begin.min(width)).chain(end..width).any(|i|screen.kind.sample(raw,row+i)!=[0;4]);
            }
            if begin>=end{continue;}
            let y=y as u32;
            let mut x=(left+begin as i32) as u32;
            let right=(left+end as i32) as u32;
            while x<right{
                let count=tiles::span(x,right);
                let offset=row+(x as i32-left) as usize;
                for (j,value) in values[..count].iter_mut().enumerate(){
                    *value=screen.kind.sample(raw,offset+j);
                }
                let fresh=self.pixels.tile(tiles::coord(x,y)).is_none();
                if !fresh||values[..count].iter().any(|p|*p!=self.background){
                    if fresh{work.claim(tiles::BYTES+512)?;}
                    self.pixels.row_mut_with(x,y,right,self.background).copy_from_slice(&values[..count]);
                }
                x+=count as u32;
            }
        }
        Ok(())
    }
}

fn records(
    input:&mut impl Read,total:usize,screen:&Screen,dest:&mut Dest<'_>,work:&mut Budget<'_>,
)->Result<()>{
    let mut seen=vec![false;screen.lengths.len()];
    let mut packed=vec![];
    let mut raw=vec![];
    let mut left=total;
    for _ in 0..screen.lengths.len(){
        work.ctx.checkpoint()?;
        let mut header=[0;66];
        input.read_exact(&mut header).map_err(|_|PACKET)?;
        let n=be(&header,0)?;
        if !(104..=MIB).contains(&n){return Err(PACKET.into());}
        left=left.checked_sub(n).ok_or(PACKET)?;
        tag(&header,4,b"BlockDataBeginChunk")?;
        let index=be(&header,46)?;
        if index>=seen.len()||seen[index]||be(&header,54)?!=256||be(&header,58)?!=256{return Err(PACKET.into());}
        let expected=screen.lengths[index] as usize;
        if expected!=0&&expected!=n{return Err(PACKET.into());}
        seen[index]=true;
        match be(&header,62)?{
            0 if n==104=>{}
            1 if n>=118=>{
                let size=be(&header,50)?;
                if size!=screen.kind.length()&&!(screen.kind==Kind::Alpha&&size==PIX/8){
                    return Err(PACKET.into());
                }
                work.raw=work.raw.checked_sub(size).ok_or(LIMIT)?;
                let mut pair=[0;8];
                input.read_exact(&mut pair).map_err(|_|PACKET)?;
                let count=u32::from_le_bytes(pair[4..8].try_into().map_err(|_|PACKET)?) as usize;
                if count!=n-112||be(&pair,0)?!=count+4{return Err(PACKET.into());}
                packed.resize(count,0);
                input.read_exact(&mut packed).map_err(|_|PACKET)?;
                unpack(&packed,&mut raw,size)?;
                dest.write(screen,index,&raw,work)?;
            }
            _=>return Err(PACKET.into()),
        }
        let mut end=[0;38];
        input.read_exact(&mut end).map_err(|_|PACKET)?;
        tag(&end,0,b"BlockDataEndChunk")?;
    }
    let mut seen_summary=0;
    while left!=0{
        let mut data=[0;42];
        input.read_exact(&mut data[..4]).map_err(|_|PACKET)?;
        let count=be(&data,0)?;
        let (flag,name)=match count{
            11=>(1,b"BlockStatus".as_slice()),
            13=>(2,b"BlockCheckSum".as_slice()),
            _=>return Err(PACKET.into()),
        };
        if seen_summary&flag!=0{return Err(PACKET.into());}
        seen_summary|=flag;
        let at=4+count*2;
        input.read_exact(&mut data[4..at+12]).map_err(|_|PACKET)?;
        tag(&data,0,name)?;
        if be(&data,at)?!=12||be(&data,at+4)?!=seen.len()||be(&data,at+8)?!=4{return Err(PACKET.into());}
        left=left.checked_sub(at+12+seen.len()*4).ok_or(PACKET)?;
        let mut rest=seen.len()*4;
        let mut ignore=[0;4096];
        while rest>0{
            let n=rest.min(ignore.len());
            input.read_exact(&mut ignore[..n]).map_err(|_|PACKET)?;
            rest-=n;
        }
    }
    Ok(())
}

pub(super) fn decode(
    src:&mut (impl Read+Seek),archive:&Archive,screen:&Screen,mask:bool,size:[u32;2],
    origin:[i32;2],work:&mut Budget<'_>,
)->Result<(Tiles,bool)>{
    if (screen.kind==Kind::Alpha)!=mask{return Err(FORMAT.into());}
    work.locations=work.locations.checked_sub(screen.lengths.len()).ok_or(LIMIT)?;
    let mut pixels=Tiles::default();
    let background=if !screen.opaque{[0;4]}else if mask{[0,0,0,65535]}else{WHITE};
    if screen.opaque&&!mask{fill(&mut pixels,size,WHITE,work)?;}
    let Some(blob)=screen.key.and_then(|key|archive.blocks.get(&key))else{
        if mask&&screen.key.is_some()||screen.lengths.iter().any(|&n|n>104){return Err(SCREEN.into());}
        return Ok((pixels,false));
    };
    work.compressed=work.compressed.checked_sub(blob.len).ok_or(LIMIT)?;
    src.seek(SeekFrom::Start(blob.at)).map_err(|_|IO)?;
    let mut dest=Dest{pixels:&mut pixels,size,origin,background,exterior:false};
    records(&mut src.take(blob.len as u64),blob.len,screen,&mut dest,work)?;
    let exterior=dest.exterior;
    Ok((pixels,exterior))
}
