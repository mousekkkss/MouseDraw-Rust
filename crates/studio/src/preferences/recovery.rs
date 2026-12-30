//! The ordinary load reads one bounded, typed record. An invalid record is
//! never replaced until its exact bytes have been saved separately.
use super::{LIMIT,State,atomic_write};
use serde_json::Value;
use sha2::{Digest,Sha256};
use std::{
    fs::{self,File,OpenOptions},io::{ErrorKind,Read,Write},
    path::{Path,PathBuf},
};
#[cfg(test)]mod tests;

const BLOCKED:&str="本机设置过大、不可读或不是普通文件。本次停用设置写入，原文件保持不变。";
const CHANGED:&str="本机设置已由其他窗口更改。请重新打开应用，已保留磁盘上的设置。";
const UNSAFE:&str="无法为旧设置保留安全副本，已停止覆盖。";
const IO:&str="无法读写设备设置文件。";
type Result<T>=std::result::Result<T,String>;

pub(super) struct Opened{
    pub state:Option<State>,
    pub groups:Option<Groups>,
    pub store:Option<Store>,
    pub note:Option<String>,
}
pub(super) struct Store{
    path:PathBuf,
    expected:Option<Vec<u8>>,
    damaged:bool,
    first_write:bool,
}
pub(super) struct Groups(serde_json::Map<String,Value>);

fn regular(meta:&fs::Metadata)->bool{
    if !meta.file_type().is_file(){return false;}
    #[cfg(windows)]{
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes()&0x400!=0{return false;}
    }
    #[cfg(unix)]{
        use std::os::unix::fs::MetadataExt;
        if meta.nlink()!=1{return false;}
    }
    true
}
fn inspect(path:&Path)->Result<Option<u64>>{
    match fs::symlink_metadata(path){
        Ok(m) if regular(&m)&&m.len()<=LIMIT=>Ok(Some(m.len())),
        Err(e) if e.kind()==ErrorKind::NotFound=>Ok(None),
        _=>Err(BLOCKED.into()),
    }
}
fn read(path:&Path)->Result<Option<Vec<u8>>>{
    let Some(len)=inspect(path)?else{return Ok(None);};
    let file=File::open(path).map_err(|_|BLOCKED)?;
    let meta=file.metadata().map_err(|_|BLOCKED)?;
    if !regular(&meta)||meta.len()!=len{return Err(BLOCKED.into());}
    let mut bytes=Vec::with_capacity(len as usize);
    file.take(LIMIT+1).read_to_end(&mut bytes).map_err(|_|BLOCKED)?;
    if bytes.len()as u64!=len{return Err(BLOCKED.into());}
    Ok(Some(bytes))
}

fn valid(raw:&[u8])->Option<State>{
    (raw.iter().find(|c|!c.is_ascii_whitespace())==Some(&b'{'))
        .then(||serde_json::from_slice(raw).ok()).flatten()
}
impl Groups{
    fn parse(raw:&[u8])->Option<Self>{
        // Only the exceptional path builds a JSON tree. Bound the number
        // and depth of its nodes independently from the byte envelope.
        let (mut in_string,mut escaped)=(false,false);
        let (mut tokens,mut depth)=(0usize,0usize);
        for &b in raw{
            if escaped{escaped=false;continue;}
            if in_string&&b==b'\\'{escaped=true;continue;}
            if b==b'"'{in_string=!in_string;continue;}
            if in_string{continue;}
            match b{
                b'{'|b'['=>{tokens+=1;depth+=1;}
                b'}'|b']'=>depth=depth.checked_sub(1)?,
                b','|b':'=>tokens+=1,
                _=>{}
            }
            if tokens>200_000||depth>64{return None;}
        }
        let Value::Object(fields)=serde_json::from_slice(raw).ok()?else{return None;};
        Some(Self(fields))
    }
    pub fn merge(mut self,dst:&mut State){
        macro_rules! retain{
            ($($key:ident),+)=>{$(
                if let Some(value)=self.0.remove(stringify!($key))
                    &&let Ok(decoded)=serde_json::from_value(value){
                    dst.$key=decoded;
                }
            )+};
        }
        // A damaged record is not permission to redirect the project library.
        if let Some(raw)=self.0.remove("project")
            &&let Ok(mut restored)=serde_json::from_value::<super::ProjectPreferences>(raw){
            restored.root=dst.project.as_ref().map(|p|p.root.clone()).unwrap_or_default();
            dst.project=Some(restored);
        }
        retain!(geometry,gradient,bucket,paths,aids,history,measures,selection,shell,dock,
            budget,choices,color,background,controls,prediction,finger_paint,
            tool,panel,layer_strip,grid,rulers);
    }
}

pub(super) fn open(path:PathBuf)->Opened{
    let Ok(expected)=read(&path)else{
        return Opened{state:None,groups:None,store:None,note:Some(BLOCKED.into())};
    };
    let mut state=expected.as_deref().and_then(valid);
    let damaged=expected.is_some()&&state.is_none();
    let mut groups=None;
    let mut note=None;
    if let Some(bad)=expected.as_deref().filter(|_|damaged){
        state=read(&path.with_extension("previous.json")).ok().flatten().as_deref().and_then(valid);
        groups=Groups::parse(bad);
        let source=match (state.is_some(),groups.is_some()){
            (true,true)=>"已从备份和可读的设置组恢复",
            (true,false)=>"已加载上次有效的备份",
            (false,true)=>"已尝试恢复可读的设置组，其他项目使用默认值",
            (false,false)=>"暂用默认设置",
        };
        note=Some(format!("本机设置损坏，{source}。保存前会单独保留原文件。"));
    }
    Opened{state,groups,store:Some(Store{path,expected,damaged,first_write:true}),note}
}

fn preserve(path:&Path,raw:&[u8])->Result<()>{
    let name=path.with_extension(format!("damaged-{:x}.json",Sha256::digest(raw)));
    if let Some(bytes)=read(&name)?{
        return if bytes==raw{Ok(())}else{Err(UNSAFE.into())};
    }
    create(&name,raw)?;
    if read(&name)?.as_deref()!=Some(raw){return Err(UNSAFE.into());}
    Ok(())
}
fn create(path:&Path,bytes:&[u8])->Result<()>{
    let mut temp=tempfile::NamedTempFile::new_in(path.parent().ok_or(IO)?).map_err(|_|IO)?;
    temp.write_all(bytes).and_then(|()|temp.as_file().sync_all()).map_err(|_|IO)?;
    temp.persist_noclobber(path).map_err(|_|CHANGED)?;
    Ok(())
}
impl Store{
    fn backup(&self,next:&[u8])->Result<()>{
        if self.damaged{
            return preserve(&self.path,self.expected.as_deref().ok_or(UNSAFE)?);
        }
        let previous=self.path.with_extension("previous.json");
        let prior=read(&previous)?;
        match (self.expected.as_deref(),prior.as_deref()){
            (Some(old),Some(p)) if old!=p=>{
                if valid(p).is_none(){preserve(&previous,p)?;}
                atomic_write(&previous,old)?;
            }
            (old,None)=>create(&previous,old.unwrap_or(next))?,
            _=>{}
        }
        Ok(())
    }
    pub fn save(&mut self,bytes:Vec<u8>)->Result<()>{
        if bytes.len()>LIMIT as usize{return Err("本机设置超过 8 MiB，未写入磁盘".into());}
        if self.expected.as_deref()==Some(bytes.as_slice()){return Ok(());}
        fs::create_dir_all(self.path.parent().ok_or(IO)?).map_err(|_|IO)?;
        let lock=self.path.with_extension("lock");
        inspect(&lock)?;
        let exclusive=OpenOptions::new().read(true).write(true).create(true).truncate(false)
            .open(lock).map_err(|_|IO)?;
        if !regular(&exclusive.metadata().map_err(|_|IO)?){return Err(BLOCKED.into());}
        mousedraw_workset::try_lock_exclusive(&exclusive).map_err(|_|"另一个窗口正在保存设置，请稍后重试")?;
        if read(&self.path)?!=self.expected{return Err(CHANGED.into());}
        if self.first_write{
            self.backup(&bytes)?;
            self.first_write=false;
        }
        if self.expected.is_some(){atomic_write(&self.path,&bytes)?;}
        else{create(&self.path,&bytes)?;}
        self.expected=Some(bytes);
        Ok(())
    }
}

pub(super) fn dock(path:&Path)->Option<crate::dock::Layout>{
    if inspect(path).ok()?? > 65536{return None;}
    let raw=read(path).ok()??;
    if raw.len()>65536{return None;}
    serde_json::from_slice(&raw).ok()
}
