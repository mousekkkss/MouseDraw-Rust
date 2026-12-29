//! Preset picker state lives outside the editor. Library writes survive a
//! closed dialog and a failed read never overwrites the previous library.
use super::*;
use std::{path::{Path,PathBuf},io::Read};
use mousedraw_psd::{grd,pat};
use fill::preset;

pub(super)enum Save{
    Open{pattern:bool},Ramps{items:Arc<Vec<Ramp>>,adobe:bool},Pattern{source:Pattern,adobe:bool},
}
enum Loaded{Library(Vec<Ramp>),Patterns(Vec<Pattern>,Vec<String>),Imported(Vec<Ramp>),Written(PathBuf)}
#[derive(Default)]
pub(super)struct Files{
    pub library:Arc<Vec<Ramp>>,
    pub builtins:Vec<Ramp>,
    pub patterns:Vec<Pattern>,
    pub status:String,
    initialized:bool,blocked:bool,dirty:bool,
    picker:Option<Save>,task:Option<Ticket<Loaded>>,writer:Option<Ticket<()>>,
    reading:bool,importing:bool,
}
fn read(path:&Path,limit:usize)->Result<Vec<u8>>{
    let f=std::fs::File::open(path).map_err(|_|"无法打开预设文件")?;
    let n=f.metadata().map_err(|_|"无法读取预设文件大小")?.len();
    if n>limit as u64{return Err("预设文件超出读取上限".into());}
    let mut data=Vec::new();
    data.try_reserve_exact(n as usize+1).map_err(|_|"无法为预设文件分配内存")?;
    f.take(n+1).read_to_end(&mut data).map_err(|_|"无法读取预设文件")?;
    if data.len()!=n as usize{return Err("预设文件在读取时发生变化".into());}
    Ok(data)
}
fn load_library(path:&Path)->Result<Vec<Ramp>>{
    if !path.try_exists().map_err(|_|"无法访问本地渐变库")?{return Ok(Vec::new());}
    let data=read(path,8*MIB)?;
    if data==b"[]"{return Ok(Vec::new());}
    preset::decode(&data)
}
fn process(path:PathBuf,pick:Save,budget:usize,ctx:&mousedraw_workset::Context)->Result<Loaded>{
    let mut w=fill::Work::new(ctx,budget);
    let out=match pick{
        Save::Open{pattern:false}=>{
            let bytes=read(&path,16*MIB)?;
            let v=if bytes.starts_with(b"8BGR"){grd::decode(&bytes)?}else{preset::decode(&bytes)?};
            return Ok(Loaded::Imported(v));
        }
        Save::Open{pattern:true}=>{
            let bytes=read(&path,(budget/2).min(fill::archive::MAX_JSON))?;
            w.reserve(bytes.len())?;
            let (v,warnings)=if bytes.starts_with(b"8BPT")||bytes.get(20..24)==Some(b"GPAT"){pat::decode_with_warnings(&bytes,&mut w)?}else{(vec![preset::decode_texture(&bytes,&mut w)?],Vec::new())};
            return Ok(Loaded::Patterns(v.into_iter().map(|(t,pixels)|Pattern{name:t.name,width:t.width,height:t.height,pixels}).collect(),warnings));
        }
        Save::Ramps{items,adobe}=>if adobe{grd::encode(&items)?}else{preset::encode(&items)?},
        Save::Pattern{source:p,adobe}=>{
            let tile=Swatch::new(p.name,[p.width,p.height]);
            if adobe{pat::encode(&[(tile,p.pixels)],&mut w)?}else{preset::encode_texture(&tile,&p.pixels,&mut w)?}
        }
    };
    ctx.checkpoint()?;
    crate::brushes::atomic_write(&path,&out)?;
    Ok(Loaded::Written(path))
}
impl Files{
    pub fn available(&self)->bool{self.picker.is_none()&&self.task.is_none()}
    pub fn choosing(&self)->bool{self.picker.is_some()}
    pub fn busy(&self)->bool{self.dirty||self.writer.is_some()||self.task.is_some()||self.choosing()}
    pub fn cancel(&mut self)->bool{
        if self.importing{
            if let Some(t)=self.task.take(){t.cancel();}
            self.importing=false;
            self.status="已取消读取".into();
            return true;
        }
        self.choosing()
    }
    pub fn prepare(&mut self){
        if self.builtins.is_empty(){self.builtins=preset::builtins();}
    }
    pub fn load(&mut self,d:&Desk){
        self.prepare();
        if self.initialized{return;}
        self.initialized=true;
        if !d.data.is_absolute(){return;}
        let path=d.data.join("gradients.json");
        match d.resources.queue().and_then(|pool|pool.submit(Priority::Background,40*MIB,move|ctx|{
            ctx.checkpoint()?;
            load_library(&path).map(Loaded::Library)
        })){
            Ok(t)=>{self.task=Some(t);self.reading=true;}
            Err(e)=>{self.blocked=true;self.status=e;}
        }
    }
    fn change(&mut self,d:&Desk){
        if self.blocked{self.status="已保留读取失败的原库，请另行导出这些修改".into();}
        else if d.data.is_absolute(){self.dirty=true;}
        d.context.request_repaint();
    }
    pub fn add(&mut self,d:&Desk,items:Vec<Ramp>)->Option<usize>{
        let n=items.len();let at=self.library.len();
        if let Err(e)=preset::import(Arc::make_mut(&mut self.library),items){self.status=e;return None;}
        self.status=format!("已加入 {n} 个渐变");self.change(d);Some(at)
    }
    pub fn delete(&mut self,d:&Desk,index:usize){
        if index>=self.library.len(){return;}
        Arc::make_mut(&mut self.library).remove(index);
        self.status="已从自定义渐变库移除".into();
        self.change(d);
    }
    pub fn pick(&mut self,d:&mut Desk,action:Save){
        if !self.available(){return;}
        let request=match &action{
            Save::Open{..}=>Request::Open,
            Save::Pattern{source,adobe}=>Request::SaveAs{name:format!("{}.{}",mousedraw_output::safe_name(&source.name),if *adobe{"pat"}else{"json"})},
            Save::Ramps{items,adobe}=>{
                let name=if items.len()==1{mousedraw_output::safe_name(&items[0].name)}else{"自定义渐变".into()};
                Request::SaveAs{name:format!("{name}.{}",if *adobe{"grd"}else{"json"})}
            }
        };
        self.status.clear();
        self.picker=Some(action);
        d.requests.push(request);
    }
    fn file(&mut self,d:&mut Desk,event:&Event)->bool{
        let Some(pick)=self.picker.as_ref()else{return false;};
        let reading=matches!(pick,Save::Open{..});
        let path=match (reading,event){
            (true,Event::Open(path))=>Some(path.clone()),
            (true,Event::OpenCancelled)=>None,
            (false,Event::SavePath(path))=>path.clone(),
            _=>return false,
        };
        let action=self.picker.take();
        if let (Some(path),Some(action))=(path,action){
            let pattern=matches!(action,Save::Open{pattern:true}|Save::Pattern{..});
            let budget=if pattern{(d.resources.limits.bytes()/2).min(768*MIB)}else{48*MIB};
            match d.resources.queue().and_then(|pool|pool.submit(Priority::Background,budget,move|ctx|process(path,action,budget,ctx))){
                Ok(t)=>{self.task=Some(t);self.importing=reading;}
                Err(e)=>self.status=e,
            }
        }
        d.context.request_repaint();true
    }
    pub fn tick(&mut self,d:&mut Desk,panel:&mut Option<Box<Panel>>){
        if let Some(result)=self.task.as_mut().and_then(Ticket::try_take){
            self.task=None;
            match result{
                Ok(Loaded::Library(v))=>self.library=Arc::new(v),
                Ok(Loaded::Imported(v))=>{
                    if let Some(i)=self.add(d,v)&&let Some(p)=panel{p.use_preset(self.library[i].clone(),Some(i));}
                }
                Ok(Loaded::Patterns(v,warnings))=>{
                    self.patterns=v;self.status=format!("已读取 {} 个图案",self.patterns.len());
                    if let Some(warning)=warnings.first(){self.status.push_str(" · ");self.status.push_str(warning);}
                    if let Some(s)=self.patterns.first()&&let Some(p)=panel{p.use_pattern(s.clone());}
                }
                Ok(Loaded::Written(path))=>{
                    if d.android{d.requests.push(Request::Share(path));}
                    self.status="已导出预设".into();
                }
                Err(e)=>{
                    if self.reading{self.blocked=true;}
                    self.status=e;
                    if self.blocked{self.status.push_str("。保留原库，本次修改请另行导出");}
                }
            }
            self.reading=false;self.importing=false;d.context.request_repaint();
            if panel.is_none()&&!self.status.is_empty(){d.message=self.status.clone();}
        }
        if let Some(done)=self.writer.as_mut().and_then(Ticket::try_take){
            self.writer=None;
            if let Err(e)=done{
                self.status=format!("保存渐变库失败，{e}。请另行导出");
                d.message=self.status.clone();
            }
        }
        if self.dirty&&self.writer.is_none()&&!self.reading{
            self.dirty=false;
            let path=d.data.join("gradients.json");
            let library=self.library.clone();
            let task=d.resources.queue().and_then(|pool|pool.submit(Priority::Background,40*MIB,move|ctx|{
                ctx.checkpoint()?;
                let bytes=if library.is_empty(){b"[]".to_vec()}else{preset::encode(&library)?};
                ctx.checkpoint()?;
                crate::brushes::atomic_write(&path,&bytes)
            }));
            match task{
                Ok(t)=>self.writer=Some(t),
                Err(e)=>{self.status=e.clone();d.message=e;}
            }
        }
    }
}
impl Desk{
    pub fn gradient_file(&mut self,e:&Event)->bool{
        if !self.gradient.files.choosing(){return false;}
        let mut files=std::mem::take(&mut self.gradient.files);
        let taken=files.file(self,e);
        self.gradient.files=files;taken
    }
}
