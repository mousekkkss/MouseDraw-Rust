//! Private, on-demand generation history. The index contains short labels
//! only. Loading parameters, pixels or 16-bit coverage requires opening one
//! record. Never persist authorization, input images or service responses.
use super::*;
use lz4_flex::block::{compress,decompress_into};
use mousedraw_canvas::{Selection,PIXELS,EDGE};
use sha2::{Digest,Sha256};
use std::{collections::BTreeSet,fs::{self,File},io::{Read,Write},path::{Path,PathBuf},time::{SystemTime,UNIX_EPOCH}};

const MAGIC:&[u8;8]=b"MDGEN\x01\r\n";
const INVALID:&str="这条生成记录不完整或已损坏";
const MISSING:&str="无法读取这条生成记录";
const SAVE:&str="生成结果未写入历史，请检查磁盘空间和权限";
const HEADER:usize=2*MIB;
const PAGE:usize=PIXELS*2;
const MAX_PAGES:usize=(512*MIB)/PAGE;
const PART:usize=256*1024;

#[derive(Clone,Serialize,Deserialize)]
pub struct Entry{
    pub id:String,pub time:u64,pub dimensions:[u32;2],pub mode:Mode,pub seed:u32,pub model:String,
    pub rat:bool,pub region:bool,pub elapsed_ms:u64,pub label:String,
}
pub struct Record{
    pub entry:Entry,
    pub plan:Plan,
    pub picture:Bytes,
    pub coverage:Option<Selection>,
}
#[derive(Clone)]
pub struct Library{root:PathBuf}
#[derive(Serialize,Deserialize)]
struct Header{
    plan:Plan,
    base:Option<u16>,
    count:usize,
    len:usize,
}
fn valid(id:&str)->bool{
    id.len()==48&&id.bytes().all(|v|v.is_ascii_hexdigit()&&!v.is_ascii_uppercase())
}
fn check(p:&Plan)->Result<()>{
    p.params.check_bounds()?;
    if p.canvas.iter().any(|&v|v==0||v>mousedraw_canvas::MAX_SIDE)||!inside(p.target(),p.canvas)
        ||p.params.size().iter().any(|&i|i==0||i>MAX_SIDE)||p.params.width.saturating_mul(p.params.height)>MAX_PIXELS
        ||p.region.as_ref().is_some_and(|s|s.len()>192||s.is_empty())||p.frame_fade>16384{
        return Err(INVALID.into());
    }
    Ok(())
}
fn emit(w:&mut File,h:&mut Sha256,data:&[u8])->Result<()>{
    h.update(data);
    w.write_all(data).map_err(|_|SAVE.into())
}
fn take(r:&mut File,h:&mut Sha256,data:&mut[u8])->Result<()>{
    r.read_exact(data).map_err(|_|INVALID)?;
    h.update(data);
    Ok(())
}
fn number(r:&mut File,h:&mut Sha256)->Result<u32>{
    let mut n=[0;4];
    take(r,h,&mut n)?;
    Ok(u32::from_le_bytes(n))
}
fn read_json<T:serde::de::DeserializeOwned>(r:&mut File,h:&mut Sha256,max:usize)->Result<T>{
    let n=number(r,h)? as usize;
    if n>max{return Err(INVALID.into());}
    let mut data=vec![0;n];
    take(r,h,&mut data)?;
    serde_json::from_slice(&data).map_err(|_|INVALID.into())
}
fn write_json<T:Serialize>(w:&mut File,h:&mut Sha256,value:&T,max:usize)->Result<()>{
    let payload=serde_json::to_vec(value).map_err(|_|SAVE)?;
    if payload.len()>max{return Err(SAVE.into());}
    emit(w,h,&(payload.len()as u32).to_le_bytes())?;
    emit(w,h,&payload)
}
impl Library{
    pub fn new(data:&Path)->Self{Self{root:data.join("generation-history")}}
    fn file(&self,id:&str)->Result<PathBuf>{
        if !valid(id){return Err(INVALID.into());}
        let p=self.root.join(format!("{id}.mdgen"));
        if !fs::symlink_metadata(&p).is_ok_and(|m|m.file_type().is_file()){return Err(MISSING.into());}
        Ok(p)
    }
    pub fn delete(&self,id:&str)->Result<()>{
        fs::remove_file(self.file(id)?).map_err(|_|"无法删除这条本机记录".into())
    }
    pub fn save(&self,plan:&Plan,picture:&Bytes,coverage:Option<&Selection>,elapsed_ms:u64,ctx:&Context)->Result<Entry>{
        ctx.checkpoint()?;
        check(plan)?;
        let meta=mousedraw_refine::image_info_with_context(picture,ctx)?;
        if meta.mime!="image/png"||picture.len()>MAX_REPLY||coverage.is_some_and(|s|s.size()!=plan.canvas||s.bytes()>MAX_PAGES*PAGE)
            ||(plan.selection||plan.frame_mask)&&coverage.is_none(){return Err(INVALID.into());}
        fs::create_dir_all(&self.root).map_err(|_|SAVE)?;
        let time=SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis()as u64;
        let mut entropy=[0u8;16];getrandom::fill(&mut entropy).map_err(|_|SAVE)?;
        let id=format!("{time:016x}{:032x}",u128::from_le_bytes(entropy));
        let e=Entry{
            id,time,dimensions:meta.size,mode:plan.params.mode,seed:plan.seed,model:plan.params.model.clone(),
            rat:plan.params.rat.is_some(),region:plan.region.is_some(),elapsed_ms,
            label:plan.params.prompt.chars().filter(|c|!c.is_control()).take(80).collect(),
        };
        let mut tmp=tempfile::NamedTempFile::new_in(&self.root).map_err(|_|SAVE)?;
        let w=tmp.as_file_mut();
        let mut hash=Sha256::new();
        emit(w,&mut hash,MAGIC)?;
        write_json(w,&mut hash,&e,4096)?;
        let mut frozen=plan.clone();
        frozen.params.seed=frozen.seed.to_string();
        if frozen.uploads_source(){frozen.params.noise_seed=frozen.noise_seed.to_string();}
        let head=Header{plan:frozen,base:coverage.map(Selection::base),count:coverage.map_or(0,|s|s.bytes()/PAGE),len:picture.len()};
        write_json(w,&mut hash,&head,HEADER)?;
        for part in picture.chunks(PART){ctx.checkpoint()?;emit(w,&mut hash,part)?;}
        if let Some(mask)=coverage{
            let mut buf=vec![0;PAGE];
            for ([x,y],values) in mask.iter(){
                ctx.checkpoint()?;
                for (b,v)in buf.chunks_exact_mut(2).zip(values){b.copy_from_slice(&v.to_le_bytes());}
                let bytes=compress(&buf);
                for n in [x,y,bytes.len()as u32]{emit(w,&mut hash,&n.to_le_bytes())?;}
                emit(w,&mut hash,&bytes)?;
            }
        }
        w.write_all(&hash.finalize()).and_then(|_|w.sync_all()).map_err(|_|SAVE)?;
        ctx.checkpoint()?;
        tmp.persist_noclobber(self.root.join(format!("{}.mdgen",e.id))).map_err(|_|SAVE)?;
        Ok(e)
    }
    fn open(&self,id:&str)->Result<(Entry,File,Sha256)>{
        let mut r=File::open(self.file(id)?).map_err(|_|MISSING)?;
        let mut hash=Sha256::new();
        let mut tag=[0;8];take(&mut r,&mut hash,&mut tag)?;
        if &tag!=MAGIC{return Err(INVALID.into());}
        let e:Entry=read_json(&mut r,&mut hash,4096)?;
        if e.id!=id||id.get(..16)!=Some(format!("{:016x}",e.time).as_str())||e.label.len()>320||e.model.len()>192{
            return Err(INVALID.into());
        }
        Ok((e,r,hash))
    }
    pub fn scan(&self,limit:usize,ctx:&Context)->Result<Vec<Entry>>{
        self.page(None,limit,ctx)
    }
    /// Descending cursor, bounded memory even with years of results.
    pub fn page(&self,before:Option<&str>,limit:usize,ctx:&Context)->Result<Vec<Entry>>{
        ctx.checkpoint()?;
        let mut ids=BTreeSet::new();
        let it=match fs::read_dir(&self.root){
            Ok(i)=>i,Err(e)if e.kind()==std::io::ErrorKind::NotFound=>return Ok(vec![]),
            Err(_)=>return Err(MISSING.into())
        };
        for (i,it)in it.enumerate(){
            if i%128==0{ctx.checkpoint()?;}
            let Some(n)=it.ok().and_then(|f|f.file_name().into_string().ok())else{continue;};
            let Some(k)=n.strip_suffix(".mdgen").filter(|v|valid(v))else{continue;};
            if before.is_some_and(|b|k>=b){continue;}
            ids.insert(k.to_owned());
            if ids.len()>limit.min(2048){ids.pop_first();}
        }
        let mut entries=vec![];
        for k in ids.into_iter().rev(){
            ctx.checkpoint()?;
            if let Ok((e,..))=self.open(&k){entries.push(e);}
        }
        Ok(entries)
    }
    /// A thumbnail never allocates a canvas-sized mask. Stream the packed
    /// tail through the digest before exposing the compressed image.
    pub fn picture(&self,id:&str,budget:usize,ctx:&Context)->Result<Bytes>{
        ctx.checkpoint()?;
        if budget<4*MIB{return Err(BUDGET.into());}
        let (entry,mut r,mut hash)=self.open(id)?;
        let Header{plan,len,base,count}=read_json(&mut r,&mut hash,HEADER)?;
        check(&plan)?;
        if len==0||len>MAX_REPLY||count>MAX_PAGES||count>0&&base.is_none(){return Err(INVALID.into());}
        if len*2+4*MIB>budget{return Err(BUDGET.into());}
        let mut image=vec![0;len];
        for chunk in image.chunks_mut(PART){ctx.checkpoint()?;take(&mut r,&mut hash,chunk)?;}
        let mut scratch=vec![0;PAGE*2];
        for _ in 0..count{
            ctx.checkpoint()?;
            let _x=number(&mut r,&mut hash)?;
            let _y=number(&mut r,&mut hash)?;
            let n=number(&mut r,&mut hash)? as usize;
            if n==0||n>scratch.len(){return Err(INVALID.into());}
            take(&mut r,&mut hash,&mut scratch[..n])?;
        }
        let mut digest=[0u8;32];
        r.read_exact(&mut digest).map_err(|_|INVALID)?;
        if digest!=<[u8;32]>::from(hash.finalize())||r.read(&mut [0]).map_err(|_|INVALID)?!=0{return Err(INVALID.into());}
        let meta=mousedraw_refine::image_info_with_context(&image,ctx)?;
        if meta.size!=entry.dimensions||meta.mime!="image/png"{return Err(INVALID.into());}
        Ok(image.into())
    }
    pub fn get(&self,id:&str,budget:usize,ctx:&Context)->Result<Record>{
        ctx.checkpoint()?;
        if budget<4*MIB{return Err(BUDGET.into());}
        let (entry,mut r,mut hash)=self.open(id)?;
        let Header{plan,len,base,count}=read_json(&mut r,&mut hash,HEADER)?;
        check(&plan)?;
        let tiles=plan.canvas.map(|n|n.div_ceil(EDGE)as usize);
        if count>MAX_PAGES||count>tiles[0]*tiles[1]||base.is_none()&&(count>0||plan.frame_mask||plan.selection)
            ||len==0||len>MAX_REPLY||plan.seed!=entry.seed||plan.params.mode!=entry.mode||plan.params.model!=entry.model{
            return Err(INVALID.into());
        }
        if (len*2).saturating_add(count*(PAGE+128)+4*MIB)>budget{return Err(BUDGET.into());}
        let mut bytes=vec![0;len];
        for part in bytes.chunks_mut(PART){ctx.checkpoint()?;take(&mut r,&mut hash,part)?;}
        let mut coverage=base.map(|v|Selection::new(plan.canvas,v));
        if let Some(mask)=&mut coverage{
            let mut low=None;
            let mut plain=vec![0;PAGE];
            let mut buf=vec![0;PAGE*2];
            for _ in 0..count{
                ctx.checkpoint()?;
                let key=[number(&mut r,&mut hash)?,number(&mut r,&mut hash)?];
                let n=number(&mut r,&mut hash)? as usize;
                if low.is_some_and(|v|key<=v)||n==0||n>buf.len(){return Err(INVALID.into());}
                low=Some(key);
                take(&mut r,&mut hash,&mut buf[..n])?;
                if decompress_into(&buf[..n],&mut plain).ok()!=Some(PAGE){return Err(INVALID.into());}
                mask.set_page(key,plain.chunks_exact(2).map(|x|u16::from_le_bytes([x[0],x[1]])).collect())?;
            }
        }
        let mut digest=[0u8;32];
        r.read_exact(&mut digest).map_err(|_|INVALID)?;
        if digest!=<[u8;32]>::from(hash.finalize())||r.read(&mut [0]).map_err(|_|INVALID)?!=0{return Err(INVALID.into());}
        let meta=mousedraw_refine::image_info_with_context(&bytes,ctx)?;
        if meta.size!=entry.dimensions||meta.mime!="image/png"{return Err(INVALID.into());}
        Ok(Record{entry,plan,picture:bytes.into(),coverage})
    }
}
