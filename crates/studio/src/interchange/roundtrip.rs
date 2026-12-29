//! A round trip is always a separate copy. Document metadata holds a relative
//! file name and a revision, never an executable, an argument or a directory.
use super::*;
use mousedraw_interchange::{self as io,photoshop};
use std::{fs::{self,File,Metadata},io::Read,time::UNIX_EPOCH};

const KEY:&str="interchange.psd.link";
const STALE:&str="PSD 刚刚发生变化，请刷新并确认后再取回";
const UNSAFE:&str="请选择当前工程目录内的普通 PSD 或 PSB 文件";
fn error(e:impl std::fmt::Display)->String{format!("PSD 往返编辑失败，{e}")}
fn valid(name:&str)->bool{
    let Some((stem,ext))=name.rsplit_once('.')else{return false;};
    if stem.is_empty()||name.len()>512||name.starts_with(['.',' '])
        ||name.chars().any(|c|c.is_control()||r#"<>:"/\|?*"#.contains(c))
        ||!matches!(ext.to_ascii_lowercase().as_str(),"psd"|"psb"){return false;}
    let base=stem.split('.').next().unwrap_or("").trim_end().to_uppercase();
    !matches!(base.as_str(),"CON"|"PRN"|"NUL"|"AUX"|"CONIN$"|"CONOUT$")&&
        !base.strip_prefix("COM").or_else(||base.strip_prefix("LPT")).is_some_and(
            |s|s.chars().count()==1&&s.starts_with(|c:char|c.is_ascii_digit()||"¹²³".contains(c)))
}
fn regular(m:&Metadata)->bool{
    #[cfg(windows)]{
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes()&0x400!=0{return false;}
    }
    !m.file_type().is_symlink()
}
fn folder(dir:&Path,create:bool)->Result<()>{
    if !dir.is_absolute(){return Err("请先在工程库选择本机目录".into());}
    if create{fs::create_dir_all(dir).map_err(error)?;}
    let m=fs::symlink_metadata(dir).map_err(error)?;
    if !m.is_dir()||!regular(&m){return Err(UNSAFE.into());}
    Ok(())
}

#[derive(Clone,Debug,PartialEq,Eq,Serialize,Deserialize)]
struct Entry{
    name:String,
    bytes:u64,
    time:u64,
}
impl Entry{
    fn parse(s:&str)->Option<Self>{
        if s.len()>1024{return None;}
        let link:Self=serde_json::from_str(s).ok()?;
        valid(&link.name).then_some(link)
    }
    fn link(doc:&Document)->Option<Self>{Self::parse(doc.metadata.get(KEY)?)}
    fn assign(&self,doc:&mut Document)->Result<()>{
        let value=serde_json::to_string(self).map_err(error)?;
        doc.metadata.insert(KEY.into(),value.into());
        Ok(())
    }
    fn read(name:&str,m:&Metadata)->Result<Self>{
        if !valid(name)||!m.is_file()||!regular(m){return Err(UNSAFE.into());}
        let time=m.modified().map_err(error)?.duration_since(UNIX_EPOCH).unwrap_or_default();
        Ok(Self{name:name.into(),bytes:m.len(),time:time.as_nanos().min(u64::MAX as u128) as u64})
    }
    fn stat(dir:&Path,name:&str)->Result<Self>{
        if !valid(name){return Err(UNSAFE.into());}
        folder(dir,false)?;
        Self::read(name,&fs::symlink_metadata(dir.join(name)).map_err(error)?)
    }
    fn verify(&self,dir:&Path,file:&File)->Result<()>{
        let visible=Self::stat(dir,&self.name)?;
        let opened=Self::read(&self.name,&file.metadata().map_err(error)?)?;
        if &visible!=self||&opened!=self{return Err(STALE.into());}
        Ok(())
    }
    fn open(&self,dir:&Path)->Result<File>{
        if &Self::stat(dir,&self.name)?!=self{return Err(STALE.into());}
        let file=open_file(&dir.join(&self.name))?;
        self.verify(dir,&file)?;
        Ok(file)
    }
    fn stem(&self)->&str{self.name.rsplit_once('.').map_or("图像",|(s,_)|s)}
}
fn open_file(path:&Path)->Result<File>{
    if !path.is_absolute(){return Err(UNSAFE.into());}
    let m=fs::symlink_metadata(path).map_err(error)?;
    if !m.is_file()||!regular(&m){return Err(UNSAFE.into());}
    let mut opts=File::options();
    opts.read(true);
    #[cfg(windows)]{
        use std::os::windows::fs::OpenOptionsExt;
        // Do not follow a file that changed into a reparse point after listing.
        opts.custom_flags(0x0020_0000).share_mode(1);
    }
    let file=opts.open(path).map_err(error)?;
    let opened=file.metadata().map_err(error)?;
    if !opened.is_file()||!regular(&opened){return Err(UNSAFE.into());}
    Ok(file)
}

fn scan(dir:&Path,ctx:&Work)->Result<Vec<Entry>>{
    if dir.is_absolute()&&!dir.try_exists().map_err(error)?{return Ok(Vec::new());}
    folder(dir,false)?;
    let mut files=Vec::new();
    for child in fs::read_dir(dir).map_err(error)?{
        ctx.checkpoint()?;
        let Ok(child)=child else{continue;};
        let Ok(name)=child.file_name().into_string()else{continue;};
        if !valid(&name){continue;}
        if let Ok(info)=child.metadata()&&let Ok(entry)=Entry::read(&name,&info){
            files.push(entry);
            if files.len()>=8192{break;}
        }
    }
    files.sort_by(|a,b|b.time.cmp(&a.time).then_with(||a.name.cmp(&b.name)));
    Ok(files)
}

#[derive(Default)]
pub(super) struct Watch{
    key:u64,
    source:Option<Arc<str>>,
    folder:PathBuf,
    pending:Option<Ticket<bool>>,
    next:Option<Instant>,
    pub changed:bool,
}
impl Watch{
    pub fn tick(&mut self,d:&Desk){
        let current=&d.projects.current;
        let raw=d.editor.doc().metadata.get(KEY);
        if self.key!=current.key||self.source.as_deref()!=raw.map(|s|&**s)||self.folder!=current.directory{
            if let Some(t)=self.pending.take(){t.cancel();}
            self.key=current.key;self.changed=false;self.next=None;
            self.source=raw.cloned();self.folder=current.directory.clone();
        }
        if self.source.is_none()||!self.folder.is_absolute()||d.gallery.open{return;}
        if let Some(t)=self.pending.as_mut(){
            if let Some(res)=t.try_take(){
                self.pending=None;self.changed=res.unwrap_or(false);
            }else{return;}
        }
        if self.changed{return;}
        let now=Instant::now();
        if let Some(next)=self.next&&next>now{d.context.request_repaint_after(next-now);return;}
        let Some(link)=self.source.as_deref().and_then(Entry::parse)else{return;};
        let dir=self.folder.clone();
        let interval=Duration::from_secs(if d.android{10}else{4});
        self.next=Some(now+interval);
        d.context.request_repaint_after(interval);
        if let Ok(pool)=d.resources.queue()&&let Ok(t)=pool.submit(Priority::Idle,32768,move|ctx|{
            ctx.checkpoint()?;
            Ok(Entry::stat(&dir,&link.name)?!=link)
        }){self.pending=Some(t);}
    }
}

enum Action{
    List,
    Create,
    Import(PathBuf),
    Link(Entry),
    Layers(Entry),
    Merged(Entry),
    External(Entry,Option<(u8,bool)>),
}
enum Done{
    Listed(Vec<Entry>),
    Associated(Entry,Vec<String>),
    Project(Entry,Box<io::Imported>),
    Composited(Entry,mousedraw_canvas::Tiles,Vec<String>),
    External(PathBuf,Option<(u8,bool)>),
}
fn fresh(dir:&Path,title:&str,large:bool,ctx:&Work)->Result<PathBuf>{
    folder(dir,true)?;
    let stem=output::safe_name(title);
    let ext=if large{"psb"}else{"psd"};
    let Destination::File(path)=library_target(dir,&format!("{stem}.{ext}"),1,ctx)?else{return Err(UNSAFE.into());};
    Ok(path)
}
fn created(path:&Path)->Result<Entry>{
    Entry::stat(path.parent().ok_or(UNSAFE)?,path.file_name().and_then(|s|s.to_str()).ok_or(UNSAFE)?)
}
fn import_copy(dir:&Path,path:&Path,ctx:&Work)->Result<Entry>{
    let mut file=open_file(path)?;
    let m=file.metadata().map_err(error)?;
    let info=photoshop::probe(&mut file)?;
    let name=path.file_stem().and_then(|s|s.to_str()).unwrap_or("导入");
    if path.parent()==Some(dir)&&let Ok(entry)=created(path){return Ok(entry);}
    let out=fresh(dir,name,info.format==photoshop::Format::Psb,ctx)?;
    let mut tmp=tempfile::NamedTempFile::new_in(dir).map_err(error)?;
    std::io::Seek::rewind(&mut file).map_err(error)?;
    let mut buffer=[0u8;65536];
    let mut total=0u64;
    loop{
        ctx.checkpoint()?;
        let n=file.read(&mut buffer).map_err(error)?;
        if n==0{break;}
        total+=n as u64;
        if total>m.len(){return Err(STALE.into());}
        tmp.write_all(&buffer[..n]).map_err(error)?;
    }
    let now=file.metadata().map_err(error)?;
    if total!=m.len()||m.modified().ok()!=now.modified().ok(){return Err(STALE.into());}
    tmp.as_file().sync_all().map_err(error)?;
    ctx.checkpoint()?;
    tmp.persist_noclobber(&out).map_err(|e|error(e.error))?;
    created(&out)
}
fn perform(action:Action,dir:&Path,title:&str,doc:&Document,budget:usize,ctx:&Work)->Result<Done>{
    ctx.checkpoint()?;
    match action{
        Action::List=>Ok(Done::Listed(scan(dir,ctx)?)),
        Action::Create=>{
            let large=doc.width.max(doc.height)>30000;
            let path=fresh(dir,&format!("{} · 往返",output::safe_name(title)),large,ctx)?;
            let opts=Settings{format:if large{Format::Psb}else{Format::Psd},..Default::default()};
            let report=output::write_file(&path,doc,&opts,budget,ctx)?;
            Ok(Done::Associated(created(&path)?,report.warnings))
        }
        Action::Import(path)=>Ok(Done::Associated(import_copy(dir,&path,ctx)?,vec![])),
        Action::Link(entry)=>{
            let mut f=entry.open(dir)?;
            photoshop::probe(&mut f)?;
            entry.verify(dir,&f)?;
            Ok(Done::Associated(entry,vec![]))
        }
        Action::External(entry,editor)=>{
            let mut file=entry.open(dir)?;
            photoshop::probe(&mut file)?;
            entry.verify(dir,&file)?;
            Ok(Done::External(dir.join(entry.name),editor))
        }
        Action::Layers(entry)=>{
            let mut file=entry.open(dir)?;
            let mut value=photoshop::read_editable(&mut file,photoshop::Mode::Layers,budget,ctx)?;
            entry.verify(dir,&file)?;
            entry.assign(&mut value.doc)?;
            ctx.checkpoint()?;
            Ok(Done::Project(entry,Box::new(value)))
        }
        Action::Merged(entry)=>{
            let mut file=entry.open(dir)?;
            let image=photoshop::read(&mut file,photoshop::Mode::Merged,budget.saturating_mul(2)/3,ctx)?;
            let target=doc.dimensions();
            let source=image.doc.dimensions();
            let reserve=image.doc.stored_tiles().saturating_mul(mousedraw_canvas::tiles::BYTES+512)
                .saturating_add(image.doc.assets.values().map(|v|v.len()).sum::<usize>());
            let remain=budget.saturating_sub(reserve);
            let pixels=if source==target&&image.doc.depth==doc.depth{
                io::flatten(&image.doc,true,remain,ctx)?
            }else{
                output::place(&image.doc,placing::placement(source,target,0),target,doc.depth,remain,ctx)?
            };
            entry.verify(dir,&file)?;
            ctx.checkpoint()?;
            Ok(Done::Composited(entry,pixels,image.warnings))
        }
    }
}

pub(super) struct Dialog{
    owner:Owner,
    dir:PathBuf,
    files:Vec<Entry>,
    selected:String,
    action:Option<Action>,
    task:Option<Ticket<Done>>,
    reading:bool,
    pub picker:bool,
    choose:bool,
    notice:String,
    failed:bool,
}
impl Dialog{
    pub fn new(d:&Desk)->Self{
        Self{
            owner:Owner::new(d),
            dir:d.projects.current.directory.clone(),
            files:vec![],
            selected:Entry::link(d.editor.doc()).map(|e|e.name).unwrap_or_default(),
            action:Some(Action::List),task:None,reading:false,picker:false,choose:false,
            notice:String::new(),failed:false,
        }
    }
    pub fn busy(&self)->bool{
        self.task.is_some()&&!self.reading||self.action.as_ref().is_some_and(|a|!matches!(a,Action::List))
    }
    pub fn receive(&mut self,path:Option<PathBuf>){
        self.picker=false;
        if let Some(p)=path{self.action=Some(Action::Import(p));}
    }
    pub fn back(&mut self)->bool{
        if self.picker{self.picker=false;return false;}
        if let Some(t)=&self.task{t.cancel();}
        !self.busy()
    }
    fn launch(&mut self,d:&Desk,action:Action)->Result<()>{
        let pool=d.resources.queue()?;
        self.reading=matches!(action,Action::List);
        let needed=match action{
            Action::List=>6*MIB,
            Action::Import(_)|Action::Link(_)|Action::External(..)=>512<<10,
            _=>if d.android{512*MIB}else{1536*MIB},
        };
        let cap=pool.stats().memory_limit.min(needed);
        let dir=self.dir.clone();
        let title=d.projects.current.title.clone();
        let (_,doc)=d.editor.snapshot();
        self.task=Some(pool.submit(Priority::Background,cap,move|ctx|{
            perform(action,&dir,&title,&doc,cap,ctx)
        })?);
        Ok(())
    }
    fn problem(&mut self,message:String){
        self.notice=message;
        self.failed=true;
    }
    fn apply(&mut self,d:&mut Desk,done:Done)->Result<bool>{
        if !self.owner.matches(d)||self.dir!=d.projects.current.directory{return Err(CHANGED.into());}
        self.failed=false;
        match done{
            Done::Listed(files)=>{
                if self.selected.is_empty()&&let Some(first)=files.first(){self.selected=first.name.clone();}
                self.files=files;
            }
            Done::Associated(entry,warnings)=>{
                d.editor.edit("关联 PSD",|doc|entry.assign(doc))?;
                d.after_history();
                self.owner=Owner::new(d);
                self.selected=entry.name.clone();
                self.files.retain(|e|e.name!=entry.name);
                self.files.insert(0,entry);
                self.notice=if warnings.is_empty(){"已关联分层副本".into()}else{warnings.join(" · ")};
                d.gallery.refresh();
            }
            Done::Project(entry,value)=>{
                let io::Imported{doc,warnings}=*value;
                d.open_generated(doc,format!("{} · 分层",entry.stem()));
                d.projects.current.directory=self.dir.clone();
                d.projects.current.source=Some(self.dir.join(entry.name));
                if !warnings.is_empty(){
                    d.projects.current.warning=warnings;
                    d.projects.report_open=true;
                }
                return Ok(false);
            }
            Done::Composited(entry,pixels,warnings)=>{
                d.editor.edit("从 PSD 取回合成图",move|doc|{
                    let id=doc.next_id();
                    let mut layer=Layer::empty(id,format!("PSD · {}",entry.stem()));
                    layer.pixels=pixels;
                    doc.layers.push(layer);
                    doc.active=id;
                    doc.edit_mask=false;
                    entry.assign(doc)?;
                    doc.canonicalize()?;
                    Ok(())
                })?;
                d.after_history();
                d.message=if warnings.is_empty(){"已作为新图层置于顶部".into()}else{warnings.join(" · ")};
                return Ok(false);
            }
            Done::External(path,editor)=>{
                if let Some((editor,choose))=editor{
                    if d.android{return Err("此设备请使用系统导出".into());}
                    d.requests.push(Request::EditPsd{path,editor,choose});
                    self.choose=false;
                }else{
                    d.requests.push(Request::Share(path));
                }
            }
        }
        Ok(true)
    }
    pub fn tick(&mut self,d:&mut Desk)->bool{
        if !self.owner.matches(d)||self.dir!=d.projects.current.directory{
            if let Some(t)=&self.task{t.cancel();}
            d.message=CHANGED.into();
            return false;
        }
        if let Some(done)=self.task.as_mut().and_then(Ticket::try_take){
            self.task=None;
            match done.and_then(|r|self.apply(d,r)){
                Ok(false)=>return false,
                Err(e)=>self.problem(e),
                _=>{}
            }
        }
        if self.task.is_none()&&let Some(action)=self.action.take(){
            self.notice.clear();self.failed=false;
            if let Err(e)=self.launch(d,action){self.problem(e);}
        }
        true
    }
    fn unlink(&mut self,d:&mut Desk){
        if !self.owner.matches(d){self.problem(CHANGED.into());return;}
        if let Err(e)=d.editor.edit("解除关联",|doc|{doc.metadata.remove(KEY);Ok(())}){self.problem(e);return;}
        d.after_history();
        self.owner=Owner::new(d);
        self.notice="已解除关联，PSD 副本仍在原位".into();
        self.failed=false;
    }
    pub fn show(&mut self,d:&mut Desk,ctx:&Context)->bool{
        let mut close=false;
        let locked=self.picker||self.task.is_some()||self.action.is_some();
        let link=Entry::link(d.editor.doc());
        let response=egui::Modal::new("psd-roundtrip".into()).show(ctx,|ui|{
            ui.set_width((ctx.screen_rect().width()-52.).clamp(192.,604.));
            ui.spacing_mut().interact_size.y=29.;
            ui.spacing_mut().item_spacing=vec2(8.,8.);
            panel::heading(ui,"PSD 往返编辑");
            ui.separator();
            egui::ScrollArea::vertical().id_salt("exchange-choices")
                .max_height((ctx.screen_rect().height()-194.).max(108.)).show(ui,|ui|{
                ui.add_enabled_ui(!locked,|ui|{
                    ui.horizontal_wrapped(|ui|{
                        ui.strong("导出当前工程");
                        let large=d.editor.doc().width.max(d.editor.doc().height)>30000;
                        if ui.button(if large{"建立分层 PSB"}else{"建立分层 PSD"}).clicked(){
                            self.action=Some(Action::Create);
                        }
                    });
                    ui.small("在当前工程旁建立独立副本。文字会栅格化，原工程保留。请在 Photoshop 或 CLIP STUDIO PAINT 中编辑并保存这份 PSD。");
                    ui.add_space(5.);
                    ui.horizontal_wrapped(|ui|{
                        ui.strong("工程库中的 PSD / PSB");
                        if ui.button("刷新").clicked(){self.action=Some(Action::List);}
                        if ui.button("导入外部副本…").clicked(){
                            self.picker=true;
                            d.requests.push(Request::Open);
                        }
                    });
                    if !self.files.is_empty(){
                        let current=self.files.iter().find(|e|e.name==self.selected).map_or("选择工程库中的文件…",|s|s.name.as_str());
                        let max=((ui.available_width()-48.)/15.).max(8.) as usize;
                        let shown=if current.chars().count()>max{
                            format!("{}…",current.chars().take(max).collect::<String>())
                        }else{current.to_string()};
                        egui::ComboBox::from_id_salt("psd-copy").selected_text(shown)
                            .width((ui.available_width()-3.).max(160.)).show_ui(ui,|ui|{
                            let height=ui.spacing().interact_size.y;
                            let scroll=egui::ScrollArea::vertical().id_salt("exchange-files").max_height(248.);
                            scroll.show_rows(ui,height,self.files.len(),|ui,range|{
                                for entry in &self.files[range]{
                                    if ui.add(egui::Button::new(&entry.name).selected(self.selected==entry.name).truncate().frame(false)).clicked(){
                                        self.selected=entry.name.clone();
                                        ui.close_menu();
                                    }
                                }
                            });
                        });
                    }else if !locked{ui.small("当前目录还没有 PSD。可新建或导入外部 PSD / PSB 副本。");}
                    if let Some(entry)=self.files.iter().find(|e|e.name==self.selected).cloned(){
                        let related=link.as_ref().is_some_and(|l|l.name==entry.name);
                        let update=related&&link.as_ref()!=Some(&entry);
                        egui::Frame::group(ui.style()).show(ui,|ui|{
                            ui.horizontal_wrapped(|ui|{
                                if update{ui.colored_label(widgets::color(ui).accent,"发现更新");}
                                else{ui.label(if related{"已关联"}else{"未关联"});}
                                ui.small(amount(entry.bytes));
                                if related{
                                    if ui.button("解除关联").clicked(){self.unlink(d);}
                                }else if ui.button("关联此文件").clicked(){self.action=Some(Action::Link(entry.clone()));}
                            });
                            ui.horizontal_wrapped(|ui|{
                                if ui.button(if d.android{"导出到系统…"}else{"查看位置"}).clicked(){
                                    self.action=Some(Action::External(entry.clone(),None));
                                }
                                if !d.android{
                                    for (editor,label) in [(0,"Photoshop"),(1,"CSP")]{
                                        if ui.button(label).clicked(){self.action=Some(Action::External(entry.clone(),Some((editor,self.choose))));}
                                    }
                                }
                            });
                            if !d.android{ui.checkbox(&mut self.choose,"重新选择程序位置");}
                        });
                    }else if !locked&&link.is_some(){
                        ui.horizontal_wrapped(|ui|{
                            ui.label("未找到已关联的副本，请检查当前目录。");
                            if ui.button("解除关联").clicked(){self.unlink(d);}
                        });
                    }
                    ui.small("关联文件保存后，画布会提示更新。取回合成图可保留外部效果，请启用 PSD 最大兼容。取回分层会另建工程，智能对象和复杂图层效果可能有差异。");
                    if d.android{ui.small("外部编辑后请再次导入保存的 PSD 副本。");}
                    if !self.notice.is_empty(){
                        ui.label(if self.failed{RichText::new(&self.notice).color(ui.visuals().error_fg_color)}else{RichText::new(&self.notice)});
                    }
                });
            });
            ui.separator();
            if locked{
                ui.horizontal_wrapped(|ui|{
                    ui.spinner();
                    ui.label(if self.picker{"请选择 PSD 或 PSB 文件"}else if self.reading{"正在刷新…"}else{"正在处理分层文件…"});
                    if !self.picker&&ui.button("取消").clicked(){close=true;}
                });
            }else{
                let entry=self.files.iter().find(|e|e.name==self.selected).cloned();
                ui.horizontal_wrapped(|ui|{
                    if ui.button("完成").clicked(){close=true;}
                    ui.add_space((ui.available_width()-266.).max(0.));
                    if ui.add_enabled(entry.is_some(),egui::Button::new("分层另建工程")).clicked(){self.action=entry.clone().map(Action::Layers);}
                    if panel::primary(ui,"取回为新图层",entry.is_some()){self.action=entry.map(Action::Merged);}
                });
            }
        });
        if self.action.is_some(){ctx.request_repaint();}
        if close||response.should_close()&&!self.picker{return !self.back();}
        true
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    const CAP:usize=48<<20;
    fn sample()->Document{
        let mut doc=Document::new(16,11,Depth::Sixteen).unwrap();
        doc.paper=None;
        doc.active_mut().pixels.row_mut(1,2,16)[0]=[22640,8819,30001,65535];
        doc
    }
    fn make(dir:&Path,doc:&Document)->Entry{
        let Done::Associated(e,_)=perform(Action::Create,dir,"临时作品",doc,CAP,&Work::standalone()).unwrap()else{panic!()};
        e
    }
    #[test]
    fn project_cannot_address_a_program_directory_device_or_stream(){
        for s in ["../out.psd","/etc/a.psd",r"..\file.psd",r"D:\x.psd","NUL.psd","com1.psb",
            "LPT¹.psb","A.psd:stuff.psd","a.psd.lnk","a.psd.exe","one.psb. ",".none.psd"]{
            assert!(!valid(s),"{s}");
            let raw=serde_json::json!({"name":s,"bytes":0,"time":0}).to_string();
            assert!(Entry::parse(&raw).is_none());
        }
        assert!(valid("往返工程.v3.PsB"));
    }
    #[test]
    fn independent_roundtrips_never_overwrite_and_stale_edits_are_rejected(){
        let temp=tempfile::tempdir().unwrap();
        let dir=temp.path();
        let doc=sample();
        let ctx=Work::standalone();
        let entry=make(dir,&doc);
        let second=make(dir,&doc);
        assert_ne!(entry.name,second.name);
        assert_eq!(scan(dir,&ctx).unwrap().len(),2);
        let Done::Project(saved,loaded)=perform(Action::Layers(entry.clone()),dir,"",&doc,CAP,&ctx).unwrap()else{panic!()};
        assert_eq!(Entry::link(&loaded.doc).as_ref(),Some(&saved));
        assert!(!loaded.doc.metadata[KEY].contains(dir.to_str().unwrap()));
        let Done::Composited(_,image,_)=perform(Action::Merged(entry.clone()),dir,"",&doc,CAP,&ctx).unwrap()else{panic!()};
        assert_eq!(image.pixel(1,2),[22640,8819,30001,65535]);
        fs::write(dir.join(&entry.name),b"new version").unwrap();
        for action in [Action::Merged(entry.clone()),Action::Layers(entry.clone()),Action::Link(entry.clone()),
            Action::External(entry,Some((0,false)))]{
            assert!(perform(action,dir,"",&doc,CAP,&ctx).is_err());
        }
        assert!(!doc.metadata.contains_key(KEY));
    }
    #[test]
    fn external_picker_without_an_extension_makes_a_local_copy_after_probing(){
        let temp=tempfile::tempdir().unwrap();
        let dir=temp.path();
        let ctx=Work::standalone();
        let entry=make(dir,&sample());
        let external=dir.join("picker");
        fs::rename(dir.join(&entry.name),&external).unwrap();
        let private=dir.join("projects");
        let copy=import_copy(&private,&external,&ctx).unwrap();
        assert!(copy.name.ends_with(".psd"));
        assert_eq!(fs::read(private.join(copy.name)).unwrap(),fs::read(&external).unwrap());
        fs::write(&external,b"not a PSD file").unwrap();
        assert!(import_copy(&private,&external,&ctx).is_err());
        assert_eq!(scan(&private,&ctx).unwrap().len(),1);
    }
    #[test]
    fn link_and_retrieve_are_undoable_and_reject_a_changed_document(){
        let temp=tempfile::tempdir().unwrap();
        let mut d=Desk::new(PathBuf::new(),false,None);
        d.projects.current.directory=temp.path().into();
        let mut ui=Dialog::new(&d);
        let entry=make(temp.path(),&sample());
        ui.apply(&mut d,Done::Associated(entry.clone(),vec![])).unwrap();
        assert_eq!(Entry::link(d.editor.doc()).as_ref(),Some(&entry));
        let n=d.editor.doc().layers.len();
        let pixels=mousedraw_canvas::Tiles::default();
        let mut stale=Dialog::new(&d);
        assert!(!ui.apply(&mut d,Done::Composited(entry,pixels,vec![])).unwrap());
        assert_eq!(d.editor.doc().layers.len(),n+1);
        assert!(stale.apply(&mut d,Done::Listed(vec![])).is_err());
        assert!(d.editor.undo());
        assert_eq!(d.editor.doc().layers.len(),n);
        assert!(d.editor.undo());
        assert!(!d.editor.doc().metadata.contains_key(KEY));
    }
}
