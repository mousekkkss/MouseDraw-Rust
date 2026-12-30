use super::*;
use std::collections::VecDeque;

const TAG:&[u8;4]=b"RAT\x01";
const HEADER:usize=4+1+8+8+4+4;
const PART:usize=(256<<10)-HEADER;
pub(super) const OFFER:u8=1;
pub(super) const REVOKE:u8=2;
pub(super) const READ:u8=3;
pub(super) const GENERATE:u8=4;
pub(super) const RESULT:u8=5;
pub(super) const CANCEL:u8=6;
pub(super) const PROGRESS:u8=7;

pub(super) struct Frame<'a>{
    pub kind:u8,
    pub grant:u64,
    pub seq:u64,
    pub total:usize,
    pub offset:usize,
    pub bytes:&'a [u8],
}

impl<'a> Frame<'a>{
    pub fn decode(data:&'a [u8])->Result<Self>{
        if data.len()<HEADER||data.len()>HEADER+PART||!data.starts_with(TAG){return Err(INVALID.into())}
        let f=Self{
            kind:data[4],
            grant:u64::from_le_bytes(data[5..13].try_into().map_err(|_|INVALID)?),
            seq:u64::from_le_bytes(data[13..21].try_into().map_err(|_|INVALID)?),
            total:u32::from_le_bytes(data[21..25].try_into().map_err(|_|INVALID)?)as usize,
            offset:u32::from_le_bytes(data[25..29].try_into().map_err(|_|INVALID)?)as usize,
            bytes:&data[HEADER..],
        };
        if f.grant==0||f.total>LIMIT||f.offset>f.total||!f.offset.is_multiple_of(PART)
            ||f.bytes.len()!=(f.total-f.offset).min(PART)||f.seq==0&&!matches!(f.kind,OFFER|REVOKE){
            return Err(INVALID.into())
        }
        let valid=match f.kind{
            OFFER=>f.seq==0&&f.total==4,
            REVOKE=>f.seq==0&&f.total==0,
            CANCEL=>f.total==0,
            PROGRESS=>f.total==1,
            READ=>f.total<=4096&&f.total>4,
            GENERATE|RESULT=>!f.bytes.is_empty(),
            _=>false,
        };
        if !valid{return Err(INVALID.into())}
        Ok(f)
    }
}
fn piece(grant:u64,kind:u8,seq:u64,offset:usize,data:&[u8])->Vec<u8>{
    let bytes=&data[offset..(offset+PART).min(data.len())];
    let mut out=Vec::with_capacity(HEADER+bytes.len()+1);
    out.extend_from_slice(TAG);
    out.push(kind);
    out.extend_from_slice(&grant.to_le_bytes());
    out.extend_from_slice(&seq.to_le_bytes());
    out.extend_from_slice(&(data.len()as u32).to_le_bytes());
    out.extend_from_slice(&(offset as u32).to_le_bytes());
    out.extend_from_slice(bytes);
    out
}
pub(super) fn control(grant:u64,kind:u8,seq:u64,bytes:&[u8])->Vec<u8>{
    piece(grant,kind,seq,0,bytes)
}

struct Stream{
    id:u64,
    kind:u8,
    bytes:Vec<u8>,
    offset:usize,
}
#[derive(Default)]
pub(super) struct Outbox{
    urgent:VecDeque<Vec<u8>>,
    data:VecDeque<Stream>,
    bytes:usize,
}
impl Outbox{
    pub fn queue(&mut self,seq:u64,kind:u8,data:Vec<u8>,cap:usize)->Result<()>{
        if data.is_empty()||data.len()>cap||self.bytes+data.len()>cap+8*MIB||self.data.len()>=8{
            return Err(LARGE.into())
        }
        self.bytes+=data.len();
        self.data.push_back(Stream{id:seq,kind,bytes:data,offset:0});
        Ok(())
    }
    pub fn control(&mut self,grant:u64,kind:u8,seq:u64,payload:&[u8])->Result<()>{
        if self.urgent.len()>=32{
            if kind==PROGRESS{return Ok(())}
            return Err(LARGE.into())
        }
        if kind==CANCEL{
            self.data.retain(|part|{
                if part.id!=seq{return true}
                self.bytes-=part.bytes.len();
                false
            });
        }
        self.urgent.push_back(control(grant,kind,seq,payload));
        Ok(())
    }
    pub fn take(&mut self,grant:u64)->Option<Vec<u8>>{
        if let Some(frame)=self.urgent.pop_front(){return Some(frame)}
        let head=self.data.front_mut()?;
        let frame=piece(grant,head.kind,head.id,head.offset,&head.bytes);
        head.offset+=frame.len()-HEADER;
        if head.offset==head.bytes.len(){
            self.bytes-=head.bytes.len();
            self.data.pop_front();
        }
        Some(frame)
    }
}
struct Partial{
    id:u64,
    kind:u8,
    bytes:Vec<u8>,
    total:usize,
    last:Instant,
}
#[derive(Default)]
pub(super) struct Inbox(Option<Partial>);
impl Inbox{
    pub fn aborted(&mut self,id:u64){
        if self.0.as_ref().is_some_and(|p|p.id==id){self.0=None;}
    }
    pub fn stale(&self)->bool{
        self.0.as_ref().is_some_and(|p|p.last.elapsed()>Duration::from_secs(45))
    }
    pub fn push(&mut self,f:&Frame<'_>,cap:usize)->Result<Option<Vec<u8>>>{
        if f.total>cap{return Err(LARGE.into())}
        if self.0.is_none(){
            if f.offset!=0{return Err(INVALID.into())}
            let mut bytes=Vec::new();
            bytes.try_reserve_exact(f.total).map_err(|_|LARGE)?;
            self.0=Some(Partial{id:f.seq,kind:f.kind,bytes,total:f.total,last:Instant::now()});
        }
        let p=self.0.as_mut().ok_or(INVALID)?;
        if p.id!=f.seq||p.kind!=f.kind||p.total!=f.total||p.bytes.len()!=f.offset{return Err(INVALID.into())}
        p.bytes.extend_from_slice(f.bytes);
        p.last=Instant::now();
        if p.bytes.len()==p.total{return Ok(self.0.take().map(|s|s.bytes))}
        Ok(None)
    }
}
