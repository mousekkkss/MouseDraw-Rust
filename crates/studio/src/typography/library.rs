//! User-selected typefaces are stored only in this application's private
//! directory. Style exchange contains no text, font bytes or filesystem paths.
use super::*;
use serde::{Serialize,Deserialize};
use std::{fs,io::{Read,Write},sync::Mutex};
const MAX_STYLE:usize=256<<10;
const BAD:&str="文字样式无效或超过 256 KiB";
const LIMIT:&str="字体超过当前内存预算，请减少不同字体或提高内存上限";
fn error(e:impl std::fmt::Display)->String{format!("本机排版资源读写失败，{e}")}
#[derive(Clone,Debug,PartialEq,Eq,Default,Serialize,Deserialize,Copy)]
#[serde(rename_all="camelCase")]
pub(super) enum Scope{#[default]Character,Paragraph,Block}
impl Scope{
    pub fn title(self)->&'static str{match self{Self::Character=>"字符样式",Self::Paragraph=>"段落样式",Self::Block=>"整层排版"}}
}
#[derive(Clone,Serialize,Deserialize)]
pub(super) struct Preset{
    pub name:String,
    pub scope:Scope,
    pub character:Character,
    #[serde(default)]paragraph:Option<Paragraph>,
    #[serde(default)]vertical:bool,
    #[serde(default)]flow:text::Flow,
    #[serde(default)]latin:text::Latin,
    #[serde(default)]valign:text::VerticalAlign,
    #[serde(default)]warp:text::Warp,
}
impl Preset{
    pub fn new(spec:&Spec,selection:Range,name:&str,scope:Scope)->Self{
        let block=scope==Scope::Block;
        Self{name:name.trim().chars().filter(|c|!c.is_control()).take(64).collect(),scope,
            character:spec.selected_character(selection),
            paragraph:(scope!=Scope::Character).then(||spec.selected_paragraph(selection)),
            vertical:block&&spec.vertical,flow:spec.flow,latin:spec.latin,valign:spec.valign,
            warp:if block{spec.warp}else{Default::default()}}
    }
    pub fn apply(&self,t:&mut Spec,r:Range){
        let area=if self.scope==Scope::Block{Range::default()}else{r};
        t.set_character(area,CharacterPatch::full(&self.character));
        if self.scope!=Scope::Character&&let Some(p)=&self.paragraph{t.set_paragraph(area,ParagraphPatch::full(p));}
        if self.scope==Scope::Block{
            t.vertical=self.vertical;t.flow=self.flow;t.latin=self.latin;t.valign=self.valign;t.warp=self.warp;
        }
    }
    fn validate(&self)->Result<()>{
        if self.name.trim().is_empty()||self.name.chars().count()>64||self.name.chars().any(char::is_control){
            return Err(BAD.into());
        }
        let mut spec=Spec::default();self.apply(&mut spec,Range::default());
        spec.validate()
    }
    pub fn stock(size:f32)->Vec<Self>{
        let mut spec=Spec::default();
        spec.character.size=size;
        spec.character.weight=true;
        spec.character.color="#be2141".into();spec.character.stroke=(size*0.06).max(1.);
        spec.character.outline="#fff5dc".into();spec.character.tracking=90.;
        spec.paragraph.align=text::Align::Center;spec.warp.style=text::Envelope::Arch;
        let title=Self::new(&spec,Range::default(),"标题",Scope::Block);
        spec.character.color="#ffffff".into();spec.character.outline="#262234".into();
        spec.character.stroke=(size*0.093).max(1.);spec.character.tracking=0.;spec.warp.style=text::Envelope::None;
        let subtitle=Self::new(&spec,Range::default(),"字幕",Scope::Block);
        vec![title,subtitle]
    }
    fn decode(data:&[u8])->Result<Self>{
        if data.len()>MAX_STYLE{return Err(BAD.into());}
        let value:serde_json::Value=serde_json::from_slice(data).map_err(|_|BAD)?;
        if value["version"].as_u64().is_some_and(|n|n!=1)||value["character"]["font"].as_str().is_none()
            ||value["bubble"]["kind"].as_str().is_some_and(|s|s!="none"){return Err(BAD.into());}
        let preset:Self=serde_json::from_value(value).map_err(|_|BAD)?;
        preset.validate()?;
        Ok(preset)
    }
    fn encode(&self)->Result<Vec<u8>>{
        self.validate()?;
        let mut value=serde_json::to_value(self).map_err(error)?;
        value["version"]=1.into();
        serde_json::to_vec_pretty(&value).map_err(error)
    }
}
#[derive(Clone)]
pub(super) struct Record{
    pub key:String,
    pub name:String,
    pub local:bool,
    path:PathBuf,
    index:u32,
}
impl Record{
    fn identify(path:&Path,bytes:&[u8],digest:Option<&str>)->Result<Vec<Self>>{
        let items=text::inspect(bytes)?;
        Ok(items.into_iter().map(|f|Self{
            key:if let Some(name)=digest{format!("MDLocal_{}_{}",name.get(..24).unwrap_or(name),f.postscript)}else{f.name.clone()},
            name:f.name,local:digest.is_some(),index:f.index,path:path.into(),
        }).collect())
    }
}
fn read_file(path:&Path,limit:usize,ctx:&Work)->Result<Vec<u8>>{
    let meta=fs::symlink_metadata(path).map_err(error)?;
    if !path.is_absolute()||!meta.is_file()||meta.len()>limit as u64{return Err("文件类型或大小超出允许范围".into());}
    let mut source=fs::File::open(path).map_err(error)?;
    let mut bytes=Vec::with_capacity(meta.len() as usize);
    let mut buf=[0u8;65536];
    loop{
        ctx.checkpoint()?;
        let n=source.read(&mut buf).map_err(error)?;
        if n==0{break;}
        if bytes.len()+n>limit{return Err(LIMIT.into());}
        bytes.extend_from_slice(&buf[..n]);
    }
    if bytes.len()!=meta.len() as usize{return Err("所选文件在读取时发生变化".into());}
    Ok(bytes)
}
fn safe_dir(path:&Path)->Result<()>{
    if !path.is_absolute(){return Err("当前设备没有可用的应用数据目录".into());}
    fs::create_dir_all(path).map_err(error)?;
    let m=fs::symlink_metadata(path).map_err(error)?;
    if !m.is_dir()||m.file_type().is_symlink(){return Err("排版资源目录不可用".into());}
    #[cfg(windows)]{
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes()&0x400!=0{return Err("目录不能是重解析点".into());}
    }
    Ok(())
}
fn save_file(path:&Path,data:&[u8],replace:bool,ctx:&Work)->Result<()>{
    let folder=path.parent().ok_or(BAD)?;
    safe_dir(folder)?;
    let mut tmp=tempfile::NamedTempFile::new_in(folder).map_err(error)?;
    tmp.write_all(data).map_err(error)?;tmp.as_file().sync_all().map_err(error)?;
    ctx.checkpoint()?;
    if replace{tmp.persist(path).map_err(|e|error(e.error))?;}
    else{tmp.persist_noclobber(path).map_err(|_|"文件已存在或无法写入，请换一个名称".to_owned())?;}
    Ok(())
}
fn scan(dir:&Path,local:bool,ctx:&Work)->Result<Vec<Record>>{
    let mut records=Vec::new();
    if !dir.is_absolute()||!dir.try_exists().map_err(error)?{return Ok(records);}
    if !fs::symlink_metadata(dir).map_err(error)?.is_dir(){return Ok(records);}
    for entry in fs::read_dir(dir).map_err(error)?.flatten().take(12000){
        ctx.checkpoint()?;
        let path=entry.path();
        let ext=path.extension().and_then(|e|e.to_str()).unwrap_or_default().to_ascii_lowercase();
        let id=if local{
            let Some(id)=path.file_stem().and_then(|e|e.to_str())else{continue;};
            if ext!="sfnt"||id.len()!=64||!id.as_bytes().iter().all(u8::is_ascii_hexdigit){continue;}
            Some(id)
        }else if matches!(ext.as_str(),"ttf"|"ttc"|"otf"|"otc"){None}else{continue;};
        let Ok(blob)=read_file(&path,text::MAX_FONT,ctx)else{continue;};
        if let Ok(mut rows)=Record::identify(&path,&blob,id){records.append(&mut rows);}
        if records.len()>=4096{break;}
    }
    records.sort_by(|a,b|a.name.cmp(&b.name));
    records.dedup_by(|a,b|a.key==b.key);
    Ok(records)
}
fn system_dirs()->Vec<PathBuf>{
    if cfg!(target_os="windows"){
        let mut dirs=Vec::new();
        if let Some(root)=std::env::var_os("SystemRoot"){dirs.push(PathBuf::from(root).join("Fonts"));}
        if let Some(root)=std::env::var_os("LOCALAPPDATA"){dirs.push(PathBuf::from(root).join("Microsoft/Windows/Fonts"));}
        dirs
    }else if cfg!(target_os="android"){
        vec![PathBuf::from("/system/fonts"),PathBuf::from("/product/fonts")]
    }else{
        vec![PathBuf::from("/usr/share/fonts/truetype/dejavu"),PathBuf::from("/usr/share/fonts/opentype/noto")]
    }
}
type Cache=Arc<Mutex<VecDeque<(PathBuf,Arc<Vec<u8>>)>>>;
pub(super) struct Bundle{
    builtins:Vec<(String,Arc<egui::FontData>)>,
    records:Vec<Record>,
    cache:Cache,
    maximum:usize,
}
impl Bundle{
    fn bytes(&self,file:&Path,ctx:&Work)->Result<Arc<Vec<u8>>>{
        if let Ok(guard)=self.cache.lock()&&let Some((_,v))=guard.iter().find(|(p,_)|p==file){return Ok(v.clone());}
        let loaded=Arc::new(read_file(file,text::MAX_FONT,ctx)?);
        if let Ok(mut guard)=self.cache.lock(){
            let mut cost=guard.iter().map(|(_,v)|v.len()).sum::<usize>()+loaded.len();
            while cost>self.maximum{
                let Some((_,v))=guard.pop_back()else{break;};
                cost=cost.saturating_sub(v.len());
            }
            if loaded.len()<=self.maximum{guard.push_front((file.into(),loaded.clone()));}
        }
        Ok(loaded)
    }
    pub fn use_faces<R>(&self,budget:usize,ctx:&Work,run:impl FnOnce(&[text::Face<'_>],usize)->Result<R>)->Result<R>{
        let mut left=budget;
        let mut data=Vec::new();
        for record in &self.records{
            let bytes=self.bytes(&record.path,ctx)?;
            if !data.iter().any(|v|Arc::ptr_eq(v,&bytes)){left=left.checked_sub(bytes.len()).ok_or(LIMIT)?;}
            data.push(bytes);
        }
        let mut list:Vec<_>=self.builtins.iter().map(|(key,font)|text::Face{key,data:font.font.as_ref(),index:font.index}).collect();
        for (record,bytes) in self.records.iter().zip(&data){list.push(text::Face{key:&record.key,data:bytes,index:record.index});}
        ctx.checkpoint()?;
        run(&list,left)
    }
}
enum Pick{Font,Style,Write(Preset)}
enum Task{Load,Enumerate,Font(PathBuf),Add(Preset),Remove(usize),Hide(Record),Read(PathBuf),Write(PathBuf,Preset)}
enum Reply{Startup(Vec<Preset>,Vec<Record>,String),System(Vec<Record>),Saved(Vec<Preset>),Imported(Vec<Record>),Removed(PathBuf),
    Applied(Preset),Written(PathBuf)}
fn process(action:Task,dir:&Path,mut styles:Vec<Preset>,budget:usize,ctx:&Work)->Result<Reply>{
    let file=dir.join("styles.json");let fonts=dir.join("Fonts");
    let persist=|styles:&[Preset]|->Result<()>{
        if styles.len()>120{return Err("本机样式已满，请先移除不再使用的样式".into());}
        let data=serde_json::to_vec(styles).map_err(error)?;
        save_file(&file,&data,true,ctx)
    };
    match action{
        Task::Load=>{
            let mut warning=String::new();
            if file.try_exists().map_err(error)?{
                let loaded=read_file(&file,MIB,ctx).and_then(|v|serde_json::from_slice::<Vec<Preset>>(&v).map_err(error));
                match loaded{
                    Ok(list) if list.len()<=120&&list.iter().all(|p|p.validate().is_ok())=>styles=list,
                    _=>{
                        ctx.checkpoint()?;
                        let backup=tempfile::Builder::new().prefix("styles-backup-").suffix(".json").tempfile_in(dir).map_err(error)?;
                        let (_,copy)=backup.keep().map_err(|e|error(e.error))?;
                        fs::copy(&file,copy).map_err(error)?;
                        warning="本机样式读取失败，已保留原文件副本".into();
                    }
                }
            }
            let records=scan(&fonts,true,ctx)?;
            Ok(Reply::Startup(styles,records,warning))
        }
        Task::Enumerate=>{
            let mut rows=vec![];
            for dir in system_dirs(){
                if let Ok(mut v)=scan(&dir,false,ctx){rows.append(&mut v);}
                ctx.checkpoint()?;
            }
            if rows.is_empty(){return Err("本机目录没有可读取的轮廓字体，可手动导入".into());}
            Ok(Reply::System(rows))
        }
        Task::Font(path)=>{
            let source=read_file(&path,text::MAX_FONT,ctx)?;
            let imported=text::decode_font(source,budget,ctx)?;
            let target=fonts.join(format!("{}.sfnt",imported.digest));
            let rows=Record::identify(&target,&imported.data,Some(&imported.digest))?;
            if !target.try_exists().map_err(error)?{save_file(&target,&imported.data,false,ctx)?;}
            else if read_file(&target,text::MAX_FONT,ctx)?!=imported.data{return Err("已缓存字体与导入内容不一致，请先移除本机副本".into());}
            Ok(Reply::Imported(rows))
        }
        Task::Add(preset)=>{
            preset.validate()?;
            styles.retain(|s|s.name!=preset.name);styles.insert(0,preset);persist(&styles)?;
            Ok(Reply::Saved(styles))
        }
        Task::Remove(i)=>{
            if i>=styles.len(){return Err(CHANGED.into());}
            styles.remove(i);persist(&styles)?;Ok(Reply::Saved(styles))
        }
        Task::Hide(record)=>{
            if !record.local||record.path.parent()!=Some(fonts.as_path())||!fs::symlink_metadata(&record.path).map_err(error)?.is_file(){return Err(BAD.into());}
            let archive=dir.join("Removed");safe_dir(&archive)?;
            let mut backup=tempfile::NamedTempFile::new_in(&archive).map_err(error)?;
            let bytes=read_file(&record.path,text::MAX_FONT,ctx)?;
            backup.write_all(&bytes).map_err(error)?;backup.as_file().sync_all().map_err(error)?;
            ctx.checkpoint()?;
            backup.keep().map_err(|e|error(e.error))?;
            fs::remove_file(&record.path).map_err(error)?;
            Ok(Reply::Removed(record.path))
        }
        Task::Read(path)=>Ok(Reply::Applied(Preset::decode(&read_file(&path,MAX_STYLE,ctx)?)?)),
        Task::Write(path,preset)=>{save_file(&path,&preset.encode()?,false,ctx)?;Ok(Reply::Written(path))}
    }
}

enum Confirm{Replace(Preset),Remove(usize),Hide(Record)}
#[derive(Default)]
pub(super) struct Library{
    pub styles:Vec<Preset>,
    pub files:Vec<Record>,
    pub epoch:u64,
    initialized:bool,
    writable:bool,
    pick:Option<Pick>,
    next:Option<Task>,
    pending:Option<Ticket<Reply>>,
    cache:Cache,
    confirm:Option<Confirm>,
    pub note:String,
}
impl Library{
    pub fn picking(&self)->bool{self.pick.is_some()}
    pub fn busy(&self)->bool{self.next.is_some()||self.pending.is_some()}
    pub fn requested(&self)->bool{self.next.is_some()}
    pub fn back(&mut self)->bool{self.confirm.take().is_some()}
    pub fn cancel_picker(&mut self)->bool{self.pick.take().is_some()}
    pub fn reset_graphics(&mut self){}
    pub fn open(&mut self,path:Option<PathBuf>)->bool{
        let Some(pick)=self.pick.take()else{return false;};
        match pick{
            Pick::Font=>self.next=path.map(Task::Font),
            Pick::Style=>self.next=path.map(Task::Read),
            Pick::Write(_)=>{self.pick=Some(pick);return false;}
        }
        true
    }
    pub fn save(&mut self,path:Option<PathBuf>)->bool{
        if !matches!(&self.pick,Some(Pick::Write(_))){return false;}
        let Some(Pick::Write(p))=self.pick.take()else{return false;};
        if let Some(path)=path{self.next=Some(Task::Write(path,p));}
        true
    }
    pub fn bundle(&self,d:&Desk,spec:&Spec)->Bundle{
        let mut builtins=Vec::new();
        let mut add=|label:&str,name:&str|{
            if let Some(font)=d.fonts.font_data.get(name){builtins.push((label.to_owned(),font.clone()));}
        };
        add("sans-serif","system-cjk");
        for (family,key) in [(egui::FontFamily::Proportional,"sans-serif"),(egui::FontFamily::Monospace,"monospace")]{
            if let Some(rows)=d.fonts.families.get(&family){
                for (i,name) in rows.iter().enumerate(){
                    if name!="system-cjk"&&name!="lucide"&&(i==0||family==egui::FontFamily::Proportional){
                        add(if i==0{key}else{name.as_str()},name);
                    }
                }
            }
        }
        let mut needed=std::collections::BTreeSet::from([spec.character.font.as_str()]);
        for run in &spec.runs{if let Some(font)=&run.style.font{needed.insert(font);}}
        let records=self.files.iter().filter(|r|needed.contains(r.key.as_str())).cloned().collect();
        Bundle{builtins,records,cache:self.cache.clone(),maximum:if d.android{64*MIB}else{180*MIB}}
    }
    pub fn name<'a>(&'a self,key:&'a str)->&'a str{
        match key{
            "sans-serif"=>"默认黑体","serif"=>"默认宋体","monospace"=>"等宽",
            _=>self.files.iter().find(|r|r.key==key).map_or_else(
                ||key.strip_prefix("MDLocal_").and_then(|rest|rest.split_once('_')).map_or(key,|(_,label)|label),
                |r|r.name.as_str()),
        }
    }
    pub fn tick(&mut self,d:&mut Desk,mut form:Option<&mut Dialog>){
        if !self.initialized&&form.is_some(){
            self.initialized=true;
            if d.data.is_absolute(){self.next=Some(Task::Load);}else{self.writable=false;}
        }
        if let Some(result)=self.pending.as_mut().and_then(Ticket::try_take){
            self.pending=None;
            match result{
                Err(e)=>self.note=e,
                Ok(Reply::Startup(styles,files,note))=>{
                    self.styles=styles;self.files=files;self.writable=true;self.note=note;self.epoch+=1;
                }
                Ok(Reply::System(files))=>{
                    self.files.retain(|r|r.local);self.note=format!("已读取 {} 个本机字体",files.len());
                    self.files.extend(files);self.epoch+=1;
                }
                Ok(Reply::Saved(styles))=>{self.styles=styles;self.note="已更新本机文字样式".into();}
                Ok(Reply::Imported(records))=>{
                    if let Some(first)=records.first(){
                        self.files.retain(|r|r.path!=first.path);
                        if let Some(dialog)=form.as_deref_mut(){
                            dialog.spec.set_character(dialog.selection,CharacterPatch{font:Some(first.key.clone()),..Default::default()});
                            dialog.record("import");
                        }
                    }
                    self.files.splice(..0,records);
                    self.note="已导入字体，原文件和系统字体保持不变".into();self.epoch+=1;
                }
                Ok(Reply::Removed(path))=>{
                    self.files.retain(|r|r.path!=path);
                    self.note="已移出本机字体列表，原工程像素仍保留".into();self.epoch+=1;
                }
                Ok(Reply::Applied(preset))=>{
                    self.note=format!("已应用「{}」，可另存到本机样式",preset.name);
                    if let Some(dialog)=form{
                        preset.apply(&mut dialog.spec,dialog.selection);
                        dialog.controls.scope=preset.scope;
                        dialog.controls.name=preset.name;
                        dialog.record("");
                    }
                }
                Ok(Reply::Written(path))=>{
                    self.note="已导出文字样式".into();
                    if d.android{d.requests.push(Request::Share(path));}
                }
            }
        }
        if self.pending.is_none()&&let Some(action)=self.next.take(){
            let dir=d.data.join("Typography");self.note.clear();
            let styles=self.styles.clone();
            let cap=match action{Task::Font(_)=>256*MIB,Task::Load|Task::Enumerate|Task::Hide(_)=>72*MIB,_=>4*MIB};
            match d.resources.queue().and_then(|q|{
                let bytes=cap.min(q.stats().memory_limit);
                if bytes<cap.min(52*MIB){return Err(LIMIT.into());}
                q.submit(Priority::Background,bytes,move|ctx|process(action,&dir,styles,bytes,ctx))
            }){
                Ok(job)=>self.pending=Some(job),Err(e)=>self.note=e,
            }
        }
    }
    fn controls(&mut self,ui:&mut Ui){
        if self.busy(){
            ui.horizontal(|ui|{ui.spinner();ui.small("正在处理本机排版资源…");});
        }else if !self.note.is_empty(){ui.label(&self.note);}
        let Some(confirm)=&self.confirm else{return;};
        let message=match confirm{
            Confirm::Replace(p)=>format!("替换同名样式「{}」？",p.name),
            Confirm::Remove(i)=>self.styles.get(*i).map_or("移除本机样式？".into(),|p|format!("移除本机样式「{}」？",p.name)),
            Confirm::Hide(r)=>format!("从本机字体列表移除「{}」所在的整个字体文件？原文件仍保留。",r.name),
        };
        egui::Frame::group(ui.style()).show(ui,|ui|{
            ui.label(message);
            ui.horizontal_wrapped(|ui|{
                if ui.button("取消").clicked(){self.confirm=None;}
                if ui.button("确认").clicked()&&let Some(request)=self.confirm.take(){
                    self.next=Some(match request{Confirm::Replace(p)=>Task::Add(p),Confirm::Remove(i)=>Task::Remove(i),Confirm::Hide(r)=>Task::Hide(r)});
                }
            });
        });
    }
    pub fn styles_ui(&mut self,d:&mut Desk,ui:&mut Ui,t:&mut Spec,r:Range,scope:&mut Scope,name:&mut String){
        self.controls(ui);
        let enabled=!self.picking()&&!self.busy()&&self.confirm.is_none();
        ui.horizontal_wrapped(|ui|{
            for value in [Scope::Character,Scope::Paragraph,Scope::Block]{ui.selectable_value(scope,value,value.title());}
        });
        ui.small(match scope{
            Scope::Character=>"保存选区开头的字形和颜色，正文和字体文件不会写入样式。",
            Scope::Paragraph=>"保存选区开头的字符和段落格式。",
            Scope::Block=>"保存字符、段落、方向和文字变形，应用时更新整层。",
        });
        ui.add(egui::TextEdit::singleline(name).hint_text("我的文字样式").desired_width(f32::INFINITY).char_limit(64));
        ui.horizontal_wrapped(|ui|{
            if ui.add_enabled(self.writable&&enabled,egui::Button::new("保存样式")).clicked(){
                let title=if name.trim().is_empty(){format!("我的{}",scope.title())}else{name.to_owned()};
                let p=Preset::new(t,r,&title,*scope);
                if self.styles.iter().any(|s|s.name==p.name){self.confirm=Some(Confirm::Replace(p));}
                else{self.next=Some(Task::Add(p));}
            }
            if ui.add_enabled(enabled,egui::Button::new("载入样式…")).clicked(){self.pick=Some(Pick::Style);d.requests.push(Request::Open);}
        });
        if !self.styles.is_empty(){ui.separator();ui.strong("本机样式");}
        let mut pending_style=None;
        let mut remove=None;
        for (index,p) in self.styles.iter().enumerate(){
            ui.horizontal(|ui|{
                let width=(ui.available_width()-84.).max(80.);
                let label=format!("{}\n{} · {} px",p.name,self.name(&p.character.font),p.character.size);
                if ui.add_sized(vec2(width,45.),egui::Button::new(label).truncate()).clicked(){p.apply(t,r);}
                ui.add_enabled_ui(enabled,|ui|{
                    if widgets::icon(ui,Icon::Download,"导出文字样式",false,29.).clicked(){
                        pending_style=Some(Pick::Write(p.clone()));
                        d.requests.push(Request::SaveAs{name:format!("{}.mdtype",mousedraw_output::safe_name(&p.name))});
                    }
                    if widgets::icon(ui,Icon::Trash2,"删除本机样式",false,29.).clicked(){remove=Some(Confirm::Remove(index));}
                });
            });
        }
        if pending_style.is_some(){self.pick=pending_style;}
        if remove.is_some(){self.confirm=remove;}
        ui.separator();ui.strong("内置样式");
        ui.horizontal(|ui|{
            let width=(ui.available_width()-12.)*0.5;
            for item in Preset::stock(t.selected_character(r).size){
                let (rect,response)=ui.allocate_exact_size(vec2(width,60.),Sense::click());
                ui.painter().rect_filled(rect,4.,C::from_rgb(244,230,222));
                let font=FontId::proportional(23.);
                for (s,ink) in [(2.,&item.character.outline),(0.,&item.character.color)]{
                    let [r,g,b]=text::rgb(ink).unwrap_or_default();
                    for dir in [Vec2::X,Vec2::Y,-Vec2::X,-Vec2::Y]{
                        ui.painter().text(rect.center()+dir*s,Align2::CENTER_CENTER,&item.name,font.clone(),C::from_rgb(r,g,b));
                    }
                }
                if response.clicked(){item.apply(t,r);}
            }
        });
    }
    pub fn fonts_ui(&mut self,d:&mut Desk,ui:&mut Ui,t:&mut Spec,r:Range,query:&mut String){
        self.controls(ui);
        let enabled=!self.busy()&&!self.picking()&&self.confirm.is_none();
        ui.horizontal_wrapped(|ui|{
            if ui.add_enabled(enabled,egui::Button::new("读取本机字体")).clicked(){self.next=Some(Task::Enumerate);}
            if ui.add_enabled(enabled&&self.writable,egui::Button::new("导入字体…")).clicked(){
                self.pick=Some(Pick::Font);d.requests.push(Request::Open);
            }
        });
        ui.small("支持 TTF、OTF、TTC、OTC、WOFF 与单字体 WOFF2，单文件最多 48 MiB。字体只保存在本设备。");
        ui.add(egui::TextEdit::singleline(query).char_limit(96).hint_text("按名称筛选字体…").desired_width(f32::INFINITY));
        let pattern=query.to_lowercase();
        let mut options=vec![("sans-serif","默认黑体",None),("monospace","等宽",None)];
        options.extend(self.files.iter().enumerate().filter(|(_,f)|pattern.is_empty()||f.name.to_lowercase().contains(&pattern))
            .map(|(i,f)|(f.key.as_str(),f.name.as_str(),f.local.then_some(i))));
        let mut changed=None;
        let mut remove=None;
        let current=t.selected_character(r).font;
        let mut chosen=None;
        egui::ScrollArea::vertical().id_salt(("font-list",&pattern)).max_height(324.).show_rows(ui,36.,options.len(),|ui,range|{
            for (key,label,local) in &options[range]{
                ui.horizontal(|ui|{
                    let name=if local.is_some(){format!("本机 · {label}")}else{label.to_string()};
                    let width=(ui.available_width()-45.).max(96.);
                    if ui.add_sized([width,36.],egui::Button::new(name).frame(false).truncate().selected(current==*key)).clicked(){
                        changed=Some((*key).to_owned());
                    }
                    if let Some(id)=*local&&enabled&&widgets::icon(ui,Icon::Trash2,"移除本机字体副本",false,29.).clicked(){remove=Some(id);}
                });
            }
        });
        if let Some(id)=remove{self.confirm=Some(Confirm::Hide(self.files[id].clone()));}
        if let Some(key)=changed{chosen=Some(key);}
        if let Some(font)=chosen{t.set_character(r,CharacterPatch{font:Some(font),..Default::default()});}
        ui.separator();
        ui.label(format!("当前字体　{}",self.name(&current)));
        if ui.button("全部文字使用默认黑体").clicked(){
            t.set_character(Range::default(),CharacterPatch{font:Some("sans-serif".into()),..Default::default()});
        }
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn style_files_contain_neither_body_text_nor_paths(){
        let mut spec=Spec{value:"never-export-body".into(),x:321.,y:88.,vertical:true,..Default::default()};
        spec.warp.style=text::Envelope::Arch;
        let p=Preset::new(&spec,Range::default(),"title",Scope::Block);
        let data=p.encode().unwrap();
        let value:serde_json::Value=serde_json::from_slice(&data).unwrap();
        for name in ["value","x","y","path","bytes","data"]{assert!(value.get(name).is_none());}
        assert!(!String::from_utf8_lossy(&data).contains(&spec.value));
        let stored=Preset::decode(&data).unwrap();
        let mut fresh=Spec::default();
        stored.apply(&mut fresh,Range::default());
        assert!(fresh.value.is_empty()&&fresh.vertical);
        assert_eq!(fresh.warp,spec.warp);
        assert!(Preset::decode(br#"{"version":1,"name":"missing"}"#).is_err());
    }
    #[test]
    fn selected_font_file_is_imported_locally_and_removal_keeps_the_source(){
        let tmp=tempfile::tempdir().unwrap();
        let root=tmp.path().join("private");
        let original=tmp.path().join("input");
        let d=Desk::new(PathBuf::new(),false,None);
        let key=&d.fonts.families[&egui::FontFamily::Monospace][0];
        let bytes=d.fonts.font_data[key].font.as_ref();
        fs::write(&original,bytes).unwrap();
        let ctx=Work::standalone();
        let Reply::Imported(records)=process(Task::Font(original.clone()),&root,vec![],128*MIB,&ctx).unwrap()else{panic!()};
        let Reply::Startup(_,rows,_)=process(Task::Load,&root,vec![],64*MIB,&ctx).unwrap()else{panic!()};
        assert_eq!(rows[0].key,records[0].key);
        process(Task::Hide(rows[0].clone()),&root,vec![],64*MIB,&ctx).unwrap();
        assert_eq!(fs::read(original).unwrap().as_slice(),bytes);
    }
}
