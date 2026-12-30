//! File pickers are bound to their initiating workbench. Import only the
//! bytes explicitly selected by the user; never resolve paths in JSON.
use super::*;
use mousedraw_refine::{fit,regions as exchange};
use mousedraw_refine_output::{self as output,Format};
use std::{io::{Read,Write},path::Path,fs::File};

#[derive(Clone)]
pub(super) enum In{Base,Reference,Candidate,Mask,Display,Regions,Board,Parameters,Subject,Model}
#[derive(Clone)]
pub(super) enum Out{Board,Regions,Parameters,Picture(Bytes),File(Format)}
enum Pick{Read(In),Write(Out)}
enum Loaded{
    Source(Board,String),
    Reference(Bytes),
    Candidate(String,Candidate),
    Mask(String,mousedraw_refine::Mask,bool),
    Frames(Vec<Frame>),
    Parameters(Params),
    Written(PathBuf,String),
    Paint(Document),
    Subject(Bytes),
    Model(Bytes),
}

struct Pending{key:u64,serial:u64,revision:u64,full:bool}
impl Pending{
    fn new(d:&Desk,b:&Book,full:bool)->Self{
        Self{key:b.key,serial:b.serial,revision:d.editor.revision(),full}
    }
}

#[derive(Default)]
pub(super) struct Files{
    picker:Option<(Pending,Pick)>,
    task:Option<(Pending,Ticket<Loaded>)>,
    pub overwrite:Option<(Board,String)>,
    pub subject:Option<Bytes>,
    pub model:Option<Bytes>,
    pub show_board:bool,
}
fn io_error(_:std::io::Error)->String{"文件读取或写入失败，请检查文件权限和存储空间".into()}
fn read(path:&Path,max:usize,ctx:&Work)->Result<Vec<u8>>{
    let mut f=File::open(path).map_err(io_error)?;
    let meta=f.metadata().map_err(io_error)?;
    if !meta.is_file()||meta.len()==0||meta.len()>max as u64{return Err("文件为空或过大，请另选文件".into());}
    let mut data=vec![];
    data.try_reserve_exact(meta.len()as usize).map_err(|_|"读取文件时内存不足")?;
    data.resize(meta.len()as usize,0);
    for chunk in data.chunks_mut(256<<10){ctx.checkpoint()?;f.read_exact(chunk).map_err(io_error)?;}
    if f.read(&mut [0]).map_err(io_error)?!=0{return Err("读取期间文件发生变化，请重新选择".into());}
    Ok(data)
}
fn source(data:Bytes,size:[u32;2],p:&Params)->Result<Board>{
    let mut board=Board::new(size);
    board.settings=p.value()?;
    board.source=Some(data);board.source_size=Some(size);
    Ok(board)
}

fn open(input:In,path:&Path,params:Params,size:[u32;2],frame:Option<Frame>,budget:usize,ctx:&Work)->Result<Loaded>{
    let max=match input{
        In::Parameters=>1<<20,In::Board=>fit::MAX_JSON,In::Regions=>exchange::MAX_JSON,
        In::Model=>32*MIB,_=>mousedraw_refine::MAX_IMAGE,
    };
    let data=read(path,max.min(budget/2),ctx)?;
    let room=budget.saturating_sub(data.len());
    match input{
        In::Board=>{
            let (board,warnings)=fit::read(&data,None,room,ctx)?;
            Ok(Loaded::Source(board,warnings.join(" · ")))
        }
        In::Regions=>Ok(Loaded::Frames(exchange::read(&data,size,room,ctx)?)),
        In::Parameters=>{
            let values=serde_json::from_slice(&data).map_err(|_|"参数文件格式不正确")?;
            Ok(Loaded::Parameters(Params::from_value(&values)?))
        }
        In::Model=>Ok(Loaded::Model(data.into())),
        _=>{
            let (clean,info)=fit::image(&data,room,ctx)?;
            let remain=room.saturating_sub(clean.len());
            match input{
                In::Base=>Ok(Loaded::Source(source(clean,info.size,&params)?,String::new())),
                In::Reference=>Ok(Loaded::Reference(clean)),
                In::Subject=>Ok(Loaded::Subject(clean)),
                In::Candidate=>{
                    let f=frame.ok_or("请先选中精修框")?;
                    let area=fit::crop_bounds(&f,size)?;
                    let mut c=Candidate::new(clean,area);
                    c.source="import".into();c.params=params.value()?;
                    Ok(Loaded::Candidate(f.id,c))
                }
                In::Mask|In::Display=>{
                    let f=frame.ok_or("请选择要附加蒙版的精修框")?;
                    let area=fit::crop_bounds(&f,size)?;
                    let image=Plane::decode(&clean,area,remain,ctx)?;
                    let mask=mousedraw_detail::matte::coverage(&image,remain.saturating_sub(image.bytes()),ctx)?;
                    drop(image);
                    let bytes=mask.png(Depth::Sixteen,remain.saturating_sub(mask.bytes()),ctx)?;
                    Ok(Loaded::Mask(f.id,mousedraw_refine::Mask::new(bytes,area),matches!(input,In::Display)))
                }
                _=>unreachable!(),
            }
        }
    }
}
struct Export{
    board:Option<Board>,boxes:Vec<Frame>,size:[u32;2],params:Params,depth:Depth,dpi:f32,
    font:Option<Arc<egui::FontData>>,
}
impl Export{
    fn write(&self,out:Out,path:PathBuf,budget:usize,ctx:&Work)->Result<Loaded>{
        let parent=path.parent().filter(|p|p.is_absolute()).ok_or("请在系统文件选择器中指定导出位置")?;
        let mut temp=tempfile::NamedTempFile::new_in(parent).map_err(io_error)?;
        let file=temp.as_file_mut();
        let mut notes=vec![];
        let board=||self.board.as_ref().ok_or("请先在独立工作台中指定底图");
        let bytes=match out{
            Out::Board=>Some(fit::write(board()?,None,budget,ctx)?),
            Out::Regions=>Some(exchange::write(&self.boxes,self.size,budget,ctx)?),
            Out::Parameters=>Some(serde_json::to_vec_pretty(&self.params.value()?).map_err(|_|"无法保存参数")?),
            Out::Picture(data)=>{
                for block in data.chunks(256<<10){ctx.checkpoint()?;file.write_all(block).map_err(io_error)?;}
                None
            }
            Out::File(format)=>{
                let options=output::Options{depth:self.depth,dpi:self.dpi,font:self.font.as_ref().map(|v|v.font.as_ref())};
                notes=output::write_with(&mut *file,board()?,None,options,&format,budget,ctx)?;
                None
            }
        };
        if let Some(data)=bytes{
            for block in data.chunks(256<<10){ctx.checkpoint()?;file.write_all(block).map_err(io_error)?;}
        }
        file.sync_all().map_err(io_error)?;
        ctx.checkpoint()?;
        temp.persist(&path).map_err(|_|"保存失败，原文件未改动")?;
        Ok(Loaded::Written(path,notes.join(" · ")))
    }
}
fn is_project(d:&Desk,path:&Path)->bool{
    let key=|p:&Path|p.as_os_str().to_string_lossy().replace('/',"\\").to_lowercase();
    let equal=|p:&Path|key(p)==key(path);
    d.projects.current.path.as_deref().is_some_and(equal)||d.projects.current.source.as_deref().is_some_and(equal)||
        d.projects.tabs.iter().any(|tab|tab.file.path.as_deref().is_some_and(equal)||tab.file.source.as_deref().is_some_and(equal))
}

impl Files{
    pub fn busy(&self)->bool{self.picker.is_some()||self.task.is_some()||self.overwrite.is_some()}
    pub fn modal(&self)->bool{self.picker.is_some()||self.overwrite.is_some()}
    pub fn cancel(&mut self){self.overwrite=None;}
    pub fn replace(&mut self,b:&mut Book,now:f64,info:&mut String){
        if let Some((board,s))=self.overwrite.take(){
            b.set_board(board,now);self.show_board=true;*info=s;
        }
    }
    pub fn open(&mut self,d:&mut Desk,b:&Book,full:bool,item:In)->Result<()>{
        if self.busy(){return Err("另一个文件操作正在进行".into());}
        self.picker=Some((Pending::new(d,b,full),Pick::Read(item)));
        d.requests.push(Request::Open);Ok(())
    }
    pub fn save(&mut self,d:&mut Desk,b:&mut Book,full:bool,item:Out)->Result<()>{
        if self.busy(){return Err("另一个文件操作正在进行".into());}
        b.merge_settings()?;
        let (suffix,ext)=match &item{
            Out::File(format)=>("精修",output::extension(b.board()?,format)?),
            Out::Picture(_)=>("生成图","png"),
            Out::Board=>("Fit","json"),
            Out::Regions=>("精修区域","json"),
            Out::Parameters=>("生成参数","json"),
        };
        let title=mousedraw_output::safe_name(&d.projects.current.title);
        self.picker=Some((Pending::new(d,b,full),Pick::Write(item)));
        d.requests.push(Request::SaveAs{name:format!("{title}-{suffix}.{ext}")});Ok(())
    }
    pub fn event(&mut self,d:&Desk,b:Option<&Book>,event:&Event)->Result<bool>{
        let Some((_,op))=&self.picker else{return Ok(false);};
        let path=match (op,event){
            (Pick::Read(_),Event::Open(p))=>Some(p.clone()),
            (Pick::Write(_),Event::SavePath(v))=>v.clone(),
            (_,Event::OpenCancelled)=>None,
            _=>return Ok(false),
        };
        let (target,op)=self.picker.take().unwrap();
        let Some(path)=path else{return Ok(true);};
        let b=b.filter(|b|b.key==target.key&&b.serial==target.serial&&b.front(d)).ok_or(CHANGED)?;
        let budget=work_limit(d);let params=b.local(target.full).clone();
        let size=b.size(d,target.full);
        let pool=d.resources.queue()?;
        let task=match op{
            Pick::Read(item)=>{
                let frame=b.frame(target.full).cloned();
                pool.submit(Priority::Background,budget,move|ctx|open(item,&path,params,size,frame,budget,ctx))?
            }
            Pick::Write(item)=>{
                if is_project(d,&path){return Err("请使用不同的文件名，保护正在编辑的原工程".into());}
                let out=Export{board:b.project.board.clone(),size,boxes:b.frames(target.full).to_vec(),params,
                    depth:d.editor.doc().depth,dpi:d.editor.doc().dpi,
                    font:d.fonts.font_data.get("system-cjk").cloned()};
                pool.submit(Priority::Background,budget,move|ctx|out.write(item,path,budget,ctx))?
            }
        };
        self.task=Some((target,task));
        Ok(true)
    }
    pub fn drawing(&mut self,d:&Desk,b:&Book,full:bool)->Result<()>{
        if self.busy()||d.editor.drawing()||d.paint.busy(){return Err("请先完成当前编辑".into());}
        let p=b.local(full).clone();
        let target=Pending::new(d,b,full);
        let doc=d.editor.doc().clone();
        let mut frames=b.project.boxes.clone();
        for f in &mut frames{f.locked=false;}
        let max=work_limit(d);
        let ticket=d.resources.queue()?.submit(Priority::Background,max,move|ctx|{
            let plane=generation::snapshot(&doc,&p,max,ctx)?;
            let bytes=plane.png(doc.depth,max.saturating_sub(plane.bytes()),ctx)?;
            let mut board=source(bytes,doc.dimensions(),&p)?;
            board.boxes=frames;
            if board.boxes.is_empty(){
                let mut f=Frame::new(generation::whole(board.size));f.name="区域 1".into();board.boxes.push(f);
            }
            Ok(Loaded::Source(board,"已冻结当前来源，后续手绘不会写入这张底图".into()))
        })?;
        self.task=Some((target,ticket));Ok(())
    }
    pub fn rasterize(&mut self,d:&Desk,b:&Book,individual:bool)->Result<()>{
        if self.busy()||!b.clean()||d.editor.drawing()||d.paint.busy(){return Err("请等待精修内容保存或落笔结束".into());}
        let bdata=b.board()?.clone();
        let target=Pending::new(d,b,true);
        let mut doc=d.editor.doc().clone();
        if bdata.size!=doc.dimensions(){return Err("底图尺寸与画布不同，请改用分层导出或先适配画布".into());}
        let id=if individual{Some(b.frame(true).ok_or("请选择一个区域")?.id.clone())}else{None};
        let max=work_limit(d);
        let task=d.resources.queue()?.submit(Priority::Background,max,move|ctx|{
            let scene=fusion::Scene::prepare(&bdata,None,doc.depth,max,ctx)?;
            let room=max.saturating_sub(scene.bytes());
            let layer=if let Some(key)=&id{scene.layer(key,room,ctx)?}
                else{scene.render(fusion::View::full(bdata.size),room,ctx)?};
            let mut item=mousedraw_canvas::Layer::empty(doc.next_id(),if individual{"精修区域"}else{"精修合成"});
            item.pixels=generation::flatten(&layer,doc.dimensions(),doc.depth,room.saturating_sub(layer.bytes()),ctx)?;
            if let Some(key)=id{mousedraw_refine::note_fit(&mut item,&key)?;}
            doc.active=item.id;doc.layers.push(item);doc.edit_mask=false;doc.validate()?;
            Ok(Loaded::Paint(doc))
        })?;
        self.task=Some((target,task));Ok(())
    }

    pub fn tick(&mut self,d:&mut Desk,b:&mut Book,refs:&mut Vec<Reference>,info:&mut String)->Result<()>{
        if d.editor.drawing()||d.paint.busy(){return Ok(());}
        let Some(done)=self.task.as_mut().and_then(|(_,task)|task.try_take())else{return Ok(());};
        let (target,_)=self.task.take().unwrap();
        let loaded=done?;
        let current=target.key==b.key&&b.front(d)&&target.serial==b.serial;
        *info=match loaded{
            Loaded::Written(path,s)=>{
                if d.android{d.requests.push(Request::Share(path));}
                if s.is_empty(){"精修内容已另存".into()}else{s}
            }
            _ if !current=>return Err(CHANGED.into()),
            Loaded::Source(board,s)=>{
                if b.project.board.is_some(){self.overwrite=Some((board,s));"原工作台已保留，等待替换确认".into()}
                else{b.set_board(board,d.now);self.show_board=true;s}
            }
            Loaded::Frames(frames)=>{
                let count=frames.len();b.add(target.full,frames,d.now)?;
                format!("已添加 {count} 个区域")
            }
            Loaded::Reference(data)=>{
                if refs.len()>=16||refs.iter().map(|r|r.data.len()).sum::<usize>()+data.len()>64*MIB{
                    return Err("参考图合计最多 16 张、64 MiB".into());
                }
                let id=getrandom::u64().map_err(|_|"无法生成本机编号")?;
                let local=b.local(target.full);
                let mut r=Reference::new(format!("reference-{id:x}"),data);
                r.kind=local.ref_type.clone();r.strength=local.ref_strength;r.fidelity=local.fidelity;
                r.vibe=refs.first().map_or_else(||generation::novel::is_v3(&local.model),|v|v.vibe);
                refs.push(r);
                "已添加参考图，仅本次会话使用".into()
            }
            Loaded::Parameters(params)=>{
                if target.full{b.remember();b.touch(d.now);}
                *b.mutable(target.full)=params;
                "已导入静态参数，服务和密钥保持不变".into()
            }
            Loaded::Candidate(id,c)=>{
                b.remember();
                let frame=b.board_mut()?.boxes.iter_mut().find(|f|f.id==id).ok_or(CHANGED)?;
                frame.push(c)?;b.touch(d.now);b.invalidate();
                "已添加候选".into()
            }
            Loaded::Mask(id,mask,display)=>{
                b.remember();
                let frame=b.board_mut()?.boxes.iter_mut().find(|f|f.id==id).ok_or(CHANGED)?;
                if display{frame.display_mask=Some(mask);}
                else{frame.mask=Some(mask);frame.extra["maskInpaintLink"]=json!(true);}
                b.touch(d.now);b.invalidate();
                "已载入蒙版".into()
            }
            Loaded::Paint(doc)=>{
                if d.editor.revision()!=target.revision{return Err("绘画已有更新，请重新栅格化".into());}
                d.editor.edit("栅格化精修",|dst|{*dst=doc;Ok(())})?;
                "已将精修置入独立图层".into()
            }
            Loaded::Subject(data)=>{self.subject=Some(data);"已选本地主体蒙版".into()}
            Loaded::Model(data)=>{self.model=Some(data);"已选择离线模型，使用前将校验张量和设备支持".into()}
        };
        Ok(())
    }
}
