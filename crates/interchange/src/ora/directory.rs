//! Preflight the central directory before the ZIP library allocates its
//! index. Accept single-volume, seekable stored or deflated ORA archives.
//! The library remains responsible for member decoding and CRC checks.
use super::*;

const MAX_MEMBERS:u64=8192;
const MAX_DIRECTORY:u64=16<<20;
fn word(b:&[u8],at:usize)->u16{u16::from_le_bytes([b[at],b[at+1]])}
fn dword(b:&[u8],at:usize)->u32{u32::from(word(b,at))|u32::from(word(b,at+2))<<16}
fn wide(b:&[u8],at:usize)->u64{u64::from(dword(b,at))|u64::from(dword(b,at+4))<<32}

fn take<const N:usize>(src:&mut (impl Read+Seek),pos:u64)->Result<[u8;N]>{
    src.seek(SeekFrom::Start(pos)).map_err(err)?;
    let mut data=[0;N];
    src.read_exact(&mut data).map_err(err)?;
    Ok(data)
}
fn agrees(small:u64,sentinel:u64,value:u64)->bool{small==sentinel||small==value}

pub(super) fn check(src:&mut (impl Read+Seek),budget:usize,ctx:&Context)->Result<(usize,usize)>{
    ctx.checkpoint()?;
    let len=src.seek(SeekFrom::End(0)).map_err(err)?;
    let tail_len=len.min(22+u64::from(u16::MAX));
    if tail_len<22{return Err(ORA.into());}
    if budget<256<<10{return Err(LIMIT.into());}
    src.seek(SeekFrom::Start(len-tail_len)).map_err(err)?;
    let mut tail=vec![0;tail_len as usize];
    src.read_exact(&mut tail).map_err(err)?;
    let i=tail.windows(4).rposition(|v|v==b"PK\x05\x06").ok_or(ORA)?;
    let end=&tail[i..];
    if end.len()<22||end.len()!=22+word(end,20)as usize||dword(end,4)!=0
        ||word(end,8)!=word(end,10){return Err(ORA.into());}
    let stop=len-end.len()as u64;
    let mut records=u64::from(word(end,10));
    let mut bytes=u64::from(dword(end,12));
    let mut start=u64::from(dword(end,16));
    let mut boundary=stop;
    if stop>=20{
        let locator=take::<20>(src,stop-20)?;
        if locator.starts_with(b"PK\x06\x07"){
            if dword(&locator,4)!=0||dword(&locator,16)!=1{return Err(ORA.into());}
            boundary=wide(&locator,8);
            if boundary.saturating_add(56)>stop-20{return Err(ORA.into());}
            let summary=take::<56>(src,boundary)?;
            if !summary.starts_with(b"PK\x06\x06")
                ||wide(&summary,4)!=stop-20-boundary-12
                ||wide(&summary,4)>(64<<10)
                ||wide(&summary,16)!=0||wide(&summary,24)!=wide(&summary,32)
                ||!agrees(records,u64::from(u16::MAX),wide(&summary,32))
                ||!agrees(bytes,u64::from(u32::MAX),wide(&summary,40))
                ||!agrees(start,u64::from(u32::MAX),wide(&summary,48)){
                return Err(ORA.into());
            }
            records=wide(&summary,32);bytes=wide(&summary,40);start=wide(&summary,48);
        }
    }
    drop(tail);
    if !(1..=MAX_MEMBERS).contains(&records)||bytes>MAX_DIRECTORY||bytes<records*46
        ||start.checked_add(bytes)!=Some(boundary){return Err(ORA.into());}
    let cost=bytes as usize*6+records as usize*1536+(128<<10);
    let free=budget.checked_sub(cost).ok_or(LIMIT)?;
    src.seek(SeekFrom::Start(start)).map_err(err)?;
    {
        let mut input=BufReader::new(&mut *src);
        let mut remaining=bytes;
        for _ in 0..records{
            ctx.checkpoint()?;
            if remaining<46{return Err(ORA.into());}
            let mut header=[0;46];
            input.read_exact(&mut header).map_err(err)?;
            let name=word(&header,28);
            if !header.starts_with(b"PK\x01\x02")||!(1..=1024).contains(&name)
                ||word(&header,8)&1!=0||!matches!(word(&header,10),0|8)||word(&header,34)!=0{
                return Err(ORA.into());
            }
            let skip=u64::from(name)+u64::from(word(&header,30))+u64::from(word(&header,32));
            remaining=remaining.checked_sub(46+skip).ok_or(ORA)?;
            input.seek_relative(skip as i64).map_err(err)?;
        }
        if remaining!=0{return Err(ORA.into());}
    }
    src.rewind().map_err(err)?;
    Ok((records as usize,free))
}

pub(super) fn xml_room(stack:&[u8],free:usize)->Result<usize>{
    // Include node arrays and attributes before roxmltree constructs the
    // tree. DTDs are disabled and layer/group count is checked separately.
    let mut cost=stack.len().saturating_mul(4).saturating_add(512<<10);
    for &c in stack{
        cost=cost.saturating_add(match c {b'<'=>192,b'='=>128,_=>0});
    }
    free.checked_sub(cost).ok_or_else(||LIMIT.into())
}
