use super::*;
use fx::icc::{self,Settings,Profile,View,Kind,Lut};
use std::{io::Read,path::PathBuf};

#[derive(Default)]
pub(in crate::filters) struct Print{
    initialized:bool,
    queued:Option<(Settings,View)>,
    load:Option<Ticket<Settings>>,
    render:Option<Ticket<Option<Lut>>>,
    pub table:Option<Lut>,
    pub(super) work:Settings,
    pub(super) flatten:bool,
    pub(super) cmyk:bool,
    custom:Option<Profile>,
    view:View,
    error:String,
}
impl Print{
    pub fn busy(&self)->bool{self.load.is_some()||self.render.is_some()}
    pub fn update(&mut self,d:&Desk,print:bool)->bool{
        let mut changed=false;
        if !self.initialized{
            self.initialized=true;
            let doc=d.editor.doc();
            if doc.assets.contains_key(icc::ASSIGNED)||doc.metadata.contains_key(icc::SETTINGS)||doc.metadata.contains_key(icc::LEGACY){
                let source=doc.clone();
                match d.resources.queue().and_then(|q|q.submit(Priority::Background,48<<20,move|ctx|{
                    ctx.checkpoint()?;
                    Settings::read(&source)
                })){
                    Ok(t)=>self.load=Some(t),Err(e)=>self.error=e
                }
            }
        }
        if let Some(result)=self.load.as_mut().and_then(Ticket::try_take){
            self.load=None;
            match result{
                Ok(mut s)=>{
                    if s.target.kind==Kind::Print{self.custom=Some(s.target.clone())}
                    else{s.target=Profile::builtin(Kind::Coated)}
                    self.work=s;
                }
                Err(e)=>self.error=e,
            }
        }
        if self.load.is_some(){return false}
        let view=if print{self.view}else{View::default()};
        if self.queued.as_ref().is_none_or(|(s,v)|*s!=self.work||*v!=view){
            if let Some(t)=self.render.take(){t.cancel()}
            changed=self.table.take().is_some();
            self.queued=Some((self.work.clone(),view));
            if view!=View::default()||!matches!(self.work.assigned.kind,Kind::Srgb|Kind::None){
                let settings=self.work.clone();
                match d.resources.queue().and_then(|q|q.submit(Priority::Background,64<<20,move|ctx|icc::display_lut(&settings,view,ctx))){
                    Ok(t)=>self.render=Some(t),Err(e)=>self.error=e
                }
            }
        }
        if let Some(result)=self.render.as_mut().and_then(Ticket::try_take){
            self.render=None;
            match result{Ok(table)=>{self.table=table;self.error.clear();changed=true},Err(e)=>self.error=e}
        }
        changed
    }
    pub(super) fn imported(&mut self,p:Profile){
        self.custom=Some(p.clone());self.work.target=p;
        self.cmyk=true;self.view.proof=true;self.error.clear()
    }
    pub(super) fn ui(&mut self,ui:&mut Ui,request:&mut Option<file::RequestKind>){
        if self.busy(){ui.horizontal(|ui|{ui.spinner();ui.weak("正在更新校样");});}
        if self.load.is_some(){return}
        if !self.error.is_empty(){ui.colored_label(Chrome::from_visuals(ui.visuals()).accent,&self.error);}
        let s=&mut self.work;
        ui.horizontal_wrapped(|ui|{ui.strong("印刷分色");ui.weak("CMYK");});
        ui.label("分色配置文件");
        ui.horizontal_wrapped(|ui|{
            egui::ComboBox::from_id_salt("separation-icc").width((ui.available_width()-91.).max(115.)).selected_text(s.target.label()).show_ui(ui,|ui|{
                if let Some(p)=&self.custom&&ui.selectable_label(s.target.kind==Kind::Print,p.label()).clicked(){
                    s.target=p.clone();self.cmyk=true
                }
                if ui.selectable_label(s.target.kind==Kind::Coated,Kind::Coated.name()).clicked(){
                    s.target=Profile::builtin(Kind::Coated);self.cmyk=false
                }
            });
            if icon(ui,Icon::Upload,"导入 CMYK 配置文件",false,31.).clicked(){*request=Some(file::RequestKind::PrintOpen)}
            if s.target.kind==Kind::Print&&icon(ui,Icon::Download,"导出配置文件",false,31.).clicked(){*request=Some(file::RequestKind::PrintSave)}
        });
        ui.horizontal_wrapped(|ui|{
            egui::ComboBox::from_id_salt("development-intent").width(110.).selected_text(icc::INTENTS[s.intent as usize]).show_ui(ui,|ui|{
                for (k,name) in icc::INTENTS.iter().enumerate(){ui.selectable_value(&mut s.intent,k as u8,*name);}
            });
            ui.add_enabled(s.intent!=3,egui::Checkbox::new(&mut s.compensate,"黑点补偿"));
        });
        let mut alpha=!self.flatten;
        if ui.checkbox(&mut alpha,"保留独立透明通道").changed(){self.flatten=!alpha}
        if s.target.kind!=Kind::Print{
            ui.weak("合成涂布纸仅供屏幕预估。导入设备的双向 CMYK ICC 后可导出分色 TIFF。");
        }else{
            ui.weak(if alpha{"直通道透明度写入第 5 通道。交付前请确认接收方支持。"}
                else{"分色前按白底合成，输出四通道的 16 位 TIFF。"});
        }
        ui.separator();
        ui.strong("屏幕校样");
        ui.horizontal_wrapped(|ui|{
            ui.checkbox(&mut self.view.proof,"模拟印刷效果");
            ui.checkbox(&mut self.view.gamut,"色域警告");
        });
        ui.horizontal_wrapped(|ui|{
            ui.checkbox(&mut s.paper,"模拟纸白");
            ui.add_enabled(!s.paper,egui::Checkbox::new(&mut s.ink,"模拟墨黑"));
        });
        ui.separator();
        ui.strong("分色前的 RGB 空间");
        ui.label(format!("工程 · {}",s.assigned.label()));
        ui.weak("分色设置仅用于本次预览和导出。应用显影不会更改工程的校样或原稿配置。");
    }
}

pub(super) fn import(path:PathBuf)->Result<Profile,String>{
    let file=std::fs::File::open(&path).map_err(|e|e.to_string())?;
    let info=file.metadata().map_err(|e|e.to_string())?;
    if !info.is_file()||info.len()>icc::MAX_BYTES as u64{return Err("ICC 文件不得超过 8 MiB".into())}
    let mut raw=Vec::with_capacity(info.len() as usize);
    file.take(icc::MAX_BYTES as u64+1).read_to_end(&mut raw).map_err(|e|e.to_string())?;
    let profile=Profile::import(raw.into(),path.file_stem().and_then(|s|s.to_str()).unwrap_or("设备 ICC"))?;
    if profile.kind!=Kind::Print{return Err("分色需要双向 CMYK 配置文件".into())}
    Ok(profile)
}
