use super::*;
use flate2::{Compression,Decompress,FlushDecompress,Status,write::ZlibEncoder};
use std::io::BufRead;
pub(super) mod rle;

fn unpack(line:&[u8],out:&mut [u8])->Res<()>{
    let (mut i,mut j)=(0,0);
    while i<line.len(){
        let code=line[i];i+=1;
        match code{
            128=>{},
            0..=127=>{
                let n=code as usize+1;
                out.get_mut(j..j+n).ok_or(BAD)?.copy_from_slice(line.get(i..i+n).ok_or(BAD)?);
                i+=n;j+=n;
            }
            _=>{
                let n=257-code as usize;
                out.get_mut(j..j+n).ok_or(BAD)?.fill(*line.get(i).ok_or(BAD)?);
                i+=1;j+=n;
            }
        }
    }
    if j!=out.len(){return Err(BAD.into());}
    Ok(())
}
fn reverse_delta(row:&mut [u8],stride:usize){
    if stride==1{
        let mut value=0u8;
        for n in row{value=value.wrapping_add(*n);*n=value;}
    }else{
        let mut value=0u16;
        for v in row.chunks_exact_mut(2){
            value=value.wrapping_add(u16::from_be_bytes([v[0],v[1]]));
            v.copy_from_slice(&value.to_be_bytes());
        }
    }
}
/// A composite stream shares its compression header and row table across
/// planes. A layer has one independent stream for each declared channel.
pub(super) fn decode<R:Read+Seek>(
    r:&mut Input<R>,head:Header,rect:Bounds,count:usize,b:&mut Budget<'_>,
    emit:impl FnMut(usize,u32,&[u8],&mut Budget<'_>)->Res<()>,
)->Res<()>{
    let compression=r.u16()?;
    decode_data(r,head,rect,count,compression,b,emit)
}
/// A plane can skip blank rows only when its destination starts with that
/// exact value. Off-canvas strips and arbitrary callbacks must see all rows.
pub(super) fn plane<R:Read+Seek>(
    r:&mut Input<R>,head:Header,rect:Bounds,blank:Option<u16>,b:&mut Budget<'_>,
    emit:impl FnMut(usize,u32,&[u8],&mut Budget<'_>)->Res<()>,
)->Res<()>{
    let compression=r.u16()?;
    if compression==1{
        let defaults=blank.map_or(rle::Defaults::Full,rle::Defaults::Value);
        return rle::decode(r,head,rect,[0,1],defaults,b,emit);
    }
    decode_data(r,head,rect,1,compression,b,emit)
}
pub(super) fn image<R:Read+Seek>(
    r:&mut Input<R>,head:Header,first:usize,white_matte:bool,b:&mut Budget<'_>,
    mut emit:impl FnMut(usize,u32,&[u8],&mut Budget<'_>)->Res<()>,
)->Res<()>{
    let count=head.channels;
    let rect=head.rectangle();
    if first==0&&!white_matte{return decode(r,head,rect,count,b,emit);}
    if first>count{return Err(BAD.into());}
    let compression=r.u16()?;
    match compression{
        0=>{
            r.skip(u64::from(rect.w)*u64::from(rect.h)*first as u64*head.stride()as u64)?;
            decode_data(r,head,rect,count-first,compression,b,|c,y,line,b|emit(c+first,y,line,b))
        }
        1=>{
            let defaults=if white_matte{rle::Defaults::WhiteMatte}else{rle::Defaults::Value(0)};
            rle::decode(r,head,rect,[first,count],defaults,b,emit)
        }
        _=>decode_data(r,head,rect,count,compression,b,|c,y,line,b|{
            if c>=first{emit(c,y,line,b)}else{Ok(())}
        })
    }
}
pub(super) fn decode_data<R:Read+Seek>(
    r:&mut Input<R>,head:Header,rect:Bounds,count:usize,compression:u16,b:&mut Budget<'_>,
    mut emit:impl FnMut(usize,u32,&[u8],&mut Budget<'_>)->Res<()>,
)->Res<()>{
    if rect.empty(){return Ok(());}
    if compression==1{return rle::decode(r,head,rect,[0,count],rle::Defaults::Full,b,emit);}
    let stride=head.stride();
    let width=rect.w as usize*stride;
    let lines=rect.h as usize*count;
    b.charge(width as u64*lines as u64)?;
    let scratch=width+if compression==0{0}else{128<<10};
    b.claim(scratch)?;
    let mut row=vec![0u8;width];
    let mut visit=|i:usize,row:&[u8],b:&mut Budget<'_>|{
        if i%32==0{b.ctx.checkpoint()?;}
        emit(i/rect.h as usize,(i%rect.h as usize) as u32,row,b)
    };
    match compression{
        0=>{
            r.end(width as u64*lines as u64)?;
            for i in 0..lines{r.exact(&mut row)?;visit(i,&row,b)?;}
        }
        2|3=>{
            let mut n=0;
            let mut quota=width as u64*lines as u64+65536;
            let mut consumed=0u64;
            while n<lines{
                // Require a complete zlib trailer. Some readers report EOF
                // after all rows even when the stream checksum was truncated.
                let mut z=Decompress::new(true);
                let mut filled=0;
                let start=n;
                loop{
                    let remaining=r.remaining().min(65536) as usize;
                    let raw=r.inner.fill_buf()?;
                    let input=&raw[..raw.len().min(remaining)];
                    let (at,out)=(z.total_in(),z.total_out());
                    let mut overflow=[0];
                    let result=z.decompress(input,if n==lines{&mut overflow}else{&mut row[filled..]},FlushDecompress::None).map_err(|_|BAD)?;
                    let used=z.total_in()-at;
                    let wrote=(z.total_out()-out) as usize;
                    r.inner.consume(used as usize);
                    r.pos+=used;
                    consumed+=used;
                    if consumed>=1<<20{
                        b.charge(consumed.saturating_sub(quota))?;
                        quota=quota.saturating_sub(consumed);
                        consumed=0;
                    }
                    if n==lines&&wrote!=0{return Err(BAD.into());}
                    filled+=wrote;
                    if filled==width{
                        if compression==3{reverse_delta(&mut row,stride);}
                        visit(n,&row,b)?;
                        n+=1;
                        filled=0;
                    }
                    if result==Status::StreamEnd{break;}
                    if used==0&&wrote==0{return Err(BAD.into());}
                }
                if n==start||filled!=0||!n.is_multiple_of(rect.h as usize){return Err(BAD.into());}
            }
            b.charge(consumed.saturating_sub(quota))?;
        }
        _=>return Err("不支持该 PSD 压缩方式".into()),
    }
    b.free+=scratch;
    Ok(())
}
pub(super) fn value(raw:&[u8],at:usize,stride:usize)->u16{
    if stride==1{word(raw[at])}else{u16::from_be_bytes([raw[at*2],raw[at*2+1]])}
}
/// Writes a horizontal span of one component, bounded to the document.
/// An absent page in a reveal-all mask means white, even when a partial
/// span of the same page becomes editable later.
pub(super) struct Plane<'a>{
    pub pixels:&'a mut Tiles,
    pub channel:usize,
    pub blank:u16,
    pub rect:Bounds,
    pub head:Header,
}
impl Plane<'_>{
    pub fn apply(&mut self,y:u32,line:Option<&[u8]>,b:&mut Budget<'_>)->Res<()>{
        self.apply_with(y,line,[0,0,0,self.blank],b)
    }
    pub fn apply_with(&mut self,y:u32,line:Option<&[u8]>,initial:Color,b:&mut Budget<'_>)->Res<()>{
        let absolute=i64::from(self.rect.y)+i64::from(y);
        if !(0..i64::from(self.head.height)).contains(&absolute){return Ok(());}
        let y=absolute as u32;
        let mut x=self.rect.x.max(0) as u32;
        let end=(self.rect.right().max(0) as u32).min(self.head.width);
        let stride=self.head.stride();
        // Each component is written once to a plane initialized with its
        // declared default. Test complete empty spans using contiguous
        // source bytes, before looking up or detaching a COW page.
        let repeated=self.blank.is_multiple_of(257).then_some(self.blank as u8);
        while x<end{
            let offset=(i64::from(x)-i64::from(self.rect.x)) as usize;
            let n=tiles::span(x,end);
            if let (Some(raw),Some(v))=(line,repeated)
                &&raw[offset*stride..(offset+n)*stride].iter().all(|&c|c==v){
                x+=n as u32;
                continue;
            }
            let at=|i|line.map_or(ONE,|buf|value(buf,offset+i,stride));
            let key=tiles::coord(x,y);
            if self.pixels.tile(key).is_none(){
                if (line.is_none()||repeated.is_none())&&(0..n).all(|i|at(i)==self.blank){x+=n as u32;continue;}
                b.claim(tiles::BYTES+512)?;
            }
            let result=self.pixels.row_mut_with(x,y,end,initial);
            for (i,p) in result.iter_mut().enumerate(){
                let v=at(i);
                if self.head.grayscale&&self.channel==0{p[..3].fill(v);}
                else{p[self.channel]=v;}
            }
            x+=n as u32;
        }
        Ok(())
    }
}

pub(super) fn encode<W:Write+Seek>(
    w:&mut Output<W>,head:Header,rect:Bounds,b:&mut Budget<'_>,
    mut fill:impl FnMut(i32,&mut [u8])->Res<()>,
)->Res<()>{
    if rect.empty(){return w.u16(0);}
    let width=rect.w as usize*head.stride();
    if b.free<width{return Err(LIMIT.into());}
    b.charge(width as u64*u64::from(rect.h))?;
    let mut line=vec![0;width];
    w.u16(2)?;
    let mut z=ZlibEncoder::new(&mut w.inner,Compression::fast());
    for i in 0..rect.h{
        if i%32==0{b.ctx.checkpoint()?;}
        fill(rect.y+i as i32,&mut line)?;
        z.write_all(&line)?;
    }
    z.finish()?;
    Ok(())
}
pub(super) fn put(line:&mut [u8],i:usize,stride:usize,value:u16){
    if stride==1{line[i]=byte(value);}
    else{line[2*i..2*i+2].copy_from_slice(&value.to_be_bytes());}
}
/// Each run and each literal carries at most 128 bytes. Never merge across
/// a scanline because PSD stores independent seek lengths for every row.
pub(super) fn pack(line:&[u8],dst:&mut Vec<u8>){
    dst.clear();
    let mut i=0;
    while i<line.len(){
        let start=i;
        while i<line.len()&&i-start<128&&
            !(i+2<line.len()&&line[i]==line[i+1]&&line[i]==line[i+2]){
            i+=1;
        }
        if i>start{
            dst.push((i-start-1) as u8);dst.extend_from_slice(&line[start..i]);continue;
        }
        while i<line.len()&&i-start<128&&line[i]==line[start]{i+=1;}
        dst.extend_from_slice(&[(257-(i-start)) as u8,line[start]]);
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn byte_runs_are_bounded_and_zeros_do_not_hide_corruption(){
        let mut packed=vec![];
        for n in [1,2,3,125,126,127,128,129,256,511,60000]{
            for period in [1,13,340]{
                let line=(0..n).map(|i|((i/period*31)%256) as u8).collect::<Vec<_>>();
                pack(&line,&mut packed);
                let mut decoded=vec![0;n];
                unpack(&packed,&mut decoded).unwrap();
                assert_eq!(decoded,line);
                assert!(unpack(&packed[..packed.len()-1],&mut decoded).is_err());
            }
        }
        assert!(unpack(&[255,2],&mut [0]).is_err());
        assert!(unpack(&[128],&mut [0]).is_err());
    }
}
