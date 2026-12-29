//! PackBits planes with implicit blank rows. Compression, checking and
//! skipping operate on the same canonical run representation, so a sparse
//! layer spanning distant corners need not expand its bounding rectangle.
use super::*;
use mousedraw_canvas::EDGE;

fn repeat(out:&mut Vec<u8>,bytes:usize,v:u8){
    for _ in 0..bytes/128{out.extend_from_slice(&[129,v]);}
    match bytes%128{
        0=>{},1=>out.extend_from_slice(&[0,v]),2=>out.extend_from_slice(&[1,v,v]),
        n=>out.extend_from_slice(&[(257-n)as u8,v]),
    }
}
fn uniform(h:Header,v:u16)->Option<u8>{
    if h.stride()==1{Some(byte(v))}else{v.is_multiple_of(257).then_some(v as u8)}
}
pub(super) enum Defaults{
    Full,
    Value(u16),
    WhiteMatte,
}
pub(super) fn decode<R:Read+Seek>(
    r:&mut Input<R>,head:Header,rect:Bounds,counts:[usize;2],defaults:Defaults,b:&mut Budget<'_>,
    mut emit:impl FnMut(usize,u32,&[u8],&mut Budget<'_>)->Res<()>,
)->Res<()>{
    let [first,count]=counts;
    if first>count||rect.empty(){return if first>count{Err(BAD.into())}else{Ok(())};}
    let width=rect.w as usize*head.stride();
    let height=rect.h as usize;
    let lines=count*height;
    let skip=first*height;
    let max=2*width+4096;
    let memory=lines*4+width*2+max+8192;
    b.claim(memory)?;
    b.charge(lines as u64*4)?;
    r.end(lines as u64*if head.long(){4}else{2})?;
    let mut lengths=Vec::with_capacity(lines-skip);
    let mut offset=0u64;
    let mut total=0u64;
    for i in 0..lines{
        if i.is_multiple_of(4096){b.ctx.checkpoint()?;}
        let n=if head.long(){r.u32()?}else{u32::from(r.u16()?)};
        if n==0||n as usize>max{return Err(BAD.into());}
        total+=u64::from(n);
        if i<skip{offset=total;}else{lengths.push(n);}
    }
    r.end(total)?;
    r.skip(offset)?;
    b.charge(total-offset)?;
    let mut row=vec![0u8;width];
    let mut canonical=Vec::with_capacity(width.div_ceil(128)*2+2);
    let mut white=vec![];
    match defaults{
        Defaults::Full=>{},
        Defaults::Value(v)=>if let Some(v)=uniform(head,v){repeat(&mut canonical,width,v);},
        Defaults::WhiteMatte=>{
            repeat(&mut canonical,width,0);
            repeat(&mut white,width,255);
        }
    }
    let white_rows=if white.is_empty(){0}else{head.colors()*height};
    let mut encoded=Vec::with_capacity(max);
    for (row_index,n) in lengths.into_iter().enumerate(){
        let i=row_index+skip;
        if i.is_multiple_of(32){b.ctx.checkpoint()?;}
        encoded.resize(n as usize,0);
        r.exact(&mut encoded)?;
        // Byte equality proves both the value and the exact row length.
        // Other valid packet choices are always fully checked and decoded.
        let expected=if i<white_rows{white.as_slice()}else{canonical.as_slice()};
        if encoded.as_slice()==expected{continue;}
        b.left=b.left.checked_sub(width as u64).ok_or(LIMIT)?;
        unpack(&encoded,&mut row)?;
        emit(i/height,(i%height)as u32,&row,b)?;
    }
    b.free+=memory;
    Ok(())
}

pub(crate) enum Backing<'a>{
    Paper(u16),
    Plane{tiles:&'a Tiles,component:usize,default:u16},
}
pub(crate) fn encode<W:Write+Seek>(w:&mut Output<W>,h:Header,rect:Bounds,source:Backing<'_>,b:&mut Budget<'_>)->Res<bool>{
    if rect.empty()||rect.x<0||rect.y<0||rect.bottom()>h.height as i32||rect.right()>h.width as i32{return Ok(false);}
    let area=u64::from(rect.w)*u64::from(rect.h);
    let stride=h.stride();
    let width=rect.w as usize*stride;
    if area<512*1024||!h.long()&&width>60000{return Ok(false);}
    let (tiles,channel,blank)=match source{
        Backing::Paper(v)=>(None,0,v),
        Backing::Plane{tiles,component,default}=>{
            if tiles.len()as u64*tiles::PIXELS as u64>area/3{return Ok(false);}
            (Some(tiles),component,default)
        }
    };
    let Some(v)=uniform(h,blank)else{return Ok(false);};
    let entry=if h.long(){4}else{2};
    let size=rect.h as usize*entry;
    let columns=rect.w.div_ceil(EDGE)as usize+1;
    let scratch=size+width*2+columns*128+8192;
    if scratch>b.free{return Ok(false);}
    let mut empty=Vec::with_capacity(width.div_ceil(128)*2+2);
    repeat(&mut empty,width,v);
    let allocation=tiles.map_or(0,|t|t.len()as u64*tiles::PIXELS as u64*stride as u64);
    b.charge(allocation+u64::from(rect.h)*(empty.len()+entry)as u64)?;
    let mut lengths=vec![0u8;size];
    w.u16(1)?;
    let pos=w.pos()?;
    w.put(&lengths)?;
    let mut line=[0u8;tiles::SIDE*2];
    let mut encoded=Vec::with_capacity(tiles::SIDE*4);
    let mut packet=Vec::with_capacity(width*2);
    let (x0,x1,y0,y1)=(rect.x as u32,rect.right()as u32,rect.y as u32,rect.bottom()as u32);
    for cy in y0/EDGE..=(y1-1)/EDGE{
        b.ctx.checkpoint()?;
        let pages=tiles.map(|t|t.window([x0/EDGE,cy],[(x1-1)/EDGE,cy]).collect::<Vec<_>>()).unwrap_or_default();
        for y in (cy*EDGE).max(y0)..((cy+1)*EDGE).min(y1){
            if y.is_multiple_of(32){b.ctx.checkpoint()?;}
            let bytes=if pages.is_empty(){&empty}else{
                packet.clear();
                let mut at=x0;
                for &([cx,_],page) in &pages{
                    let start=(cx*EDGE).max(x0);
                    let end=((cx+1)*EDGE).min(x1);
                    repeat(&mut packet,(start-at)as usize*stride,v);
                    let len=(end-start)as usize;
                    let a=tiles::offset(start,y);
                    for (i,p) in page.pixels()[a..a+len].iter().enumerate(){put(&mut line,i,stride,p[channel]);}
                    pack(&line[..len*stride],&mut encoded);
                    packet.extend_from_slice(&encoded);
                    at=end;
                }
                repeat(&mut packet,(x1-at)as usize*stride,v);
                &packet
            };
            let offset=(y-y0)as usize*entry;
            let n=bytes.len();
            if entry==2&&n>65535{return Err(HUGE.into());}
            lengths[offset..offset+entry].copy_from_slice(&(n as u32).to_be_bytes()[4-entry..]);
            w.put(bytes)?;
        }
    }
    let end=w.pos()?;
    w.goto(pos)?;w.put(&lengths)?;w.goto(end)?;
    Ok(true)
}
