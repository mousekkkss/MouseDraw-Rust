//! Read-only checks for a revision that would leave the application. These
//! never change a digest, a document, a path or the bytes a caller supplied.
//! Run on a file worker or collaboration actor, never in the UI.
use super::*;
use mousedraw_workset::Context;
use mousedraw_mds::{AttachmentProbe,ATTACHMENT_PREFIX,probe_attachment};
use std::{io::Cursor,sync::Arc};

pub const PRIVATE:&str="检测到凭据或需要清理的工程记录，未另存或发送原件。请移除敏感内容并另存独立副本后再试。";
const LARGE:&str="内嵌原件层数过深、总量过大或检查预算不足，未发送或写出原件。请先整理工程。";
const UNSAFE:&str="内嵌工程不完整或含无法核对的历史记录，请另存独立副本再试";
const PROJECTS:usize=128;
const DEPTH:u8=6;
const STEP:usize=128<<10;

struct Guard<'a>{
    ctx:&'a Context,
    remaining:usize,
    projects:usize,
}

impl<'a> Guard<'a>{
    fn new(cap:usize,ctx:&'a Context)->Self{
        Self{ctx,remaining:cap.saturating_mul(4).min(1<<30),projects:PROJECTS}
    }
    fn charge(&mut self,n:usize)->Result<()>{
        self.ctx.checkpoint()?;
        self.remaining=self.remaining.checked_sub(n).ok_or(LARGE)?;
        Ok(())
    }

    fn property(&mut self,name:&str,text:&str,cap:usize)->Result<()>{
        self.charge(name.len())?;
        if protected(name){return Err(PRIVATE.into());}
        self.text(name,cap,0)?;
        self.text(text,cap,0)
    }

    // Inspect tokens in the representation that will actually be sent.
    // Building a JSON object first would discard earlier duplicate keys.
    fn text(&mut self,text:&str,cap:usize,depth:u8)->Result<()>{
        if text.is_empty(){return Ok(());}
        self.charge(text.len())?;
        if depth>3||text.len()>cap{return Err(LARGE.into());}
        let b=text.as_bytes();
        let mut i=0usize;
        while i<b.len(){
            let start=i.saturating_sub(192);
            let end=(i+STEP).min(b.len());
            self.ctx.checkpoint()?;
            if literal(&b[start..end]){return Err(PRIVATE.into());}
            i=end;
        }
        if !b.contains(&b'"'){return Ok(());}
        let mut i=0;
        while let Some(start)=b[i..].iter().position(|c|*c==b'"').map(|n|n+i){
            let mut end=start+1;
            let mut escaped=false;
            while end<b.len()&&b[end]!=b'"'{
                if b[end]==b'\\'{escaped=true;end+=1;}
                end+=1;
                if end%STEP==0{self.ctx.checkpoint()?;}
            }
            if end>=b.len(){break;}
            i=end+1;
            let mut p=i;
            while p<b.len()&&b[p].is_ascii_whitespace(){p+=1;}
            let is_key=b.get(p)==Some(&b':');
            let part=&text[start+1..end];
            if !escaped{
                if is_key&&protected(part){return Err(PRIVATE.into());}
                continue;
            }
            let cost=part.len().saturating_mul(3);
            if cost>cap{return Err(LARGE.into());}
            let Ok(raw)=serde_json::from_str::<String>(&text[start..i])else{
                return Err(UNSAFE.into());
            };
            if is_key&&protected(&raw){return Err(PRIVATE.into());}
            self.text(&raw,cap.saturating_sub(cost),depth+1)?;
        }
        Ok(())
    }

    fn attachment(&mut self,name:&str,data:&[u8],depth:u8,cap:usize)->Result<()>{
        self.property(name,"",cap)?;
        let kind=probe_attachment(name,data);
        if kind==AttachmentProbe::Project{
            if depth>=DEPTH{return Err(LARGE.into());}
            self.projects=self.projects.checked_sub(1).ok_or(LARGE)?;
            self.charge(data.len())?;
            if data.starts_with(mousedraw_mds::MAGIC){
                let ctx=self.ctx;
                let mut reader=mousedraw_mds::Reader::new_with_limit(Cursor::new(data),cap)?;
                reader.visit_embedded(cap,ctx,|key,bytes,binary,free|{
                    if binary{return self.attachment(key,bytes,depth+1,free);}
                    self.property(key,std::str::from_utf8(bytes).map_err(|_|UNSAFE)?,free)
                })?;
            }else{
                self.legacy(data,depth+1,cap)?;
            }
        }else if kind==AttachmentProbe::SecondaryOnly{
            return Err(UNSAFE.into());
        }else if kind==AttachmentProbe::Text&&let Ok(s)=std::str::from_utf8(data){
            self.text(s,cap,0)?;
        }
        Ok(())
    }

    fn legacy(&mut self,data:&[u8],depth:u8,cap:usize)->Result<()>{
        let mut budget=Budget(cap);
        let dir=directory::open(&mut Cursor::new(data),data.len() as u64,false,&mut budget)?;
        let fields=directory::json_slice(data,dir.mdraw)?;
        self.text(fields,budget.0,0)?;
        // Older archives can split a signature or a UTF-8 BOM after just
        // two bytes. Probe across parts, including the redundant MDS 2 slot.
        // Photos and other ordinary binary payloads stay unassembled.
        let mut probe=[0u8;ATTACHMENT_PREFIX];
        for asset in &dir.assets{
            self.ctx.checkpoint()?;
            let piece=|n:usize|section(data,&dir,n);
            let mut at=0;
            for (i,&id) in asset.parts.iter().enumerate(){
                if i%256==0{self.ctx.checkpoint()?;}
                let bytes=piece(id)?;
                let n=bytes.len().min(probe.len()-at);
                probe[at..at+n].copy_from_slice(&bytes[..n]);
                at+=n;
                if at==probe.len(){break;}
            }
            match probe_attachment("",&probe[..at]){
                AttachmentProbe::SecondaryOnly=>return Err(UNSAFE.into()),
                AttachmentProbe::Project if depth>=DEPTH=>return Err(LARGE.into()),
                AttachmentProbe::Binary=>continue,
                _=>{}
            }
            if asset.size>self.remaining{return Err(LARGE.into());}
            if let [id]=asset.parts.as_slice(){
                let bytes=piece(*id)?;
                if hash(bytes)!=dir.blocks[*id].digest{return Err(UNSAFE.into());}
                self.attachment("",bytes,depth,budget.0)?;
            }else{
                let free=budget.0.checked_sub(asset.size).ok_or(LARGE)?;
                let mut bytes=Vec::new();
                bytes.try_reserve_exact(asset.size).map_err(|_|LARGE)?;
                for &id in &asset.parts{
                    self.ctx.checkpoint()?;
                    let part=piece(id)?;
                    if hash(part)!=dir.blocks[id].digest{return Err(UNSAFE.into());}
                    bytes.extend_from_slice(part);
                }
                self.attachment("",&bytes,depth,free)?;
            }
        }
        Ok(())
    }
}

fn section<'a>(data:&'a[u8],dir:&directory::Directory,n:usize)->Result<&'a[u8]>{
    let block=dir.blocks.get(n).ok_or(UNSAFE)?;
    let start=usize::try_from(block.offset).map_err(|_|UNSAFE)?;
    data.get(start..start.checked_add(block.size).ok_or(UNSAFE)?).ok_or_else(||UNSAFE.into())
}
fn protected(field:&str)->bool{
    if field.len()>512{return false;}
    let key=field.bytes().filter(u8::is_ascii_alphanumeric).map(|c|c.to_ascii_lowercase() as char).collect::<String>();
    matches!(key.as_str(),"password"|"token"|"passphrase"|"secret"|"bearer"|"cookie"|"authorization"
        |"authkey"|"authheader"|"authorizationheader"|"setcookie"|"sessionid"|"sessionkey"|"credentials")
        ||["apikey","privatekey","accesstoken","refreshtoken","clientsecret","accesskey","secretkey",
            "password","servicekey","authkey","authtoken","signingkey","sessiontoken","secretaccess"]
            .iter().any(|s|key.contains(s))
        ||["token","credential","credentials","secret","authorization","passphrase"].iter().any(|v|key.ends_with(v))
}

fn literal(data:&[u8])->bool{
    let lower=data.to_ascii_lowercase();
    let contains=|needle:&[u8]|lower.windows(needle.len()).any(|w|w==needle);
    if contains(b"private key-----")||contains(b"bearer ")||contains(b"authorization: basic "){return true;}
    for part in lower.split(|c|!c.is_ascii_alphanumeric()&&!matches!(*c,b'-'|b'_'|b'.')){
        if part.len()<18{continue;}
        if [b"sk-".as_slice(),b"pst-",b"ghp_",b"github_pat_",b"xoxb-",b"xoxp-",b"akia"]
            .iter().any(|v|part.starts_with(v)){return true;}
        if part.starts_with(b"eyj")&&part.iter().filter(|v|**v==b'.').count()>=2{return true;}
    }
    false
}

/// Verify a new or modified document before sharing it. The prior revision
/// must already have passed this check. Only pointer-identical fields and
/// blobs with the same key are skipped. Drawing pages are never traversed.
pub fn check(prior:Option<&Document>,doc:&Document,cap:usize,ctx:&Context)->Result<()>{
    ctx.checkpoint()?;
    let mut guard=Guard::new(cap,ctx);
    let mut properties=|current:&std::collections::BTreeMap<String,Arc<str>>,
                        old:Option<&std::collections::BTreeMap<String,Arc<str>>>|->Result<()>{
        for (k,v) in current{
            if old.and_then(|prev|prev.get(k)).is_some_and(|p|Arc::ptr_eq(p,v)){continue;}
            guard.property(k,v,cap)?;
        }
        Ok(())
    };
    properties(&doc.metadata,prior.map(|d|&d.metadata))?;
    for (i,layer) in doc.layers.iter().enumerate(){
        ctx.checkpoint()?;
        let was=prior.and_then(|d|d.layers.get(i)).filter(|old|old.id==layer.id);
        properties(&layer.metadata,was.map(|l|&l.metadata))?;
    }
    for (i,layer) in doc.layers.iter().enumerate(){
        if !prior.and_then(|d|d.layers.get(i)).is_some_and(|old|old.id==layer.id&&old.name==layer.name){
            guard.text(&layer.name,cap,0)?;
        }
    }
    for name in doc.planes.keys(){
        if prior.is_some_and(|d|d.planes.contains_key(name)){continue;}
        guard.property(name,"",cap)?;
    }
    for (name,bytes) in &doc.assets{
        ctx.checkpoint()?;
        if prior.and_then(|d|d.assets.get(name)).is_some_and(|p|Arc::ptr_eq(p,bytes)){continue;}
        guard.attachment(name,bytes,0,cap)?;
    }
    ctx.checkpoint()
}

/// Validate a serialized directory independently of its normalized form.
pub fn serialized(text:&str,cap:usize,ctx:&Context)->Result<()>{
    Guard::new(cap,ctx).text(text,cap,0)
}

/// Check a compact MDS object before returning its byte stream unchanged.
pub fn embedded(bytes:&[u8],cap:usize,ctx:&Context)->Result<()>{
    if !bytes.starts_with(MAGIC)&&!bytes.starts_with(MDRAW)&&!bytes.starts_with(mousedraw_mds::MAGIC){
        return Err(UNSAFE.into());
    }
    Guard::new(cap,ctx).attachment("",bytes,0,cap)
}
