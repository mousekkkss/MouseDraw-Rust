use super::*;
use std::{io::{Read,Write},path::PathBuf};
use mousedraw_output::{Format,Settings};
use mousedraw_canvas::Depth;
use serde::{Serialize,Deserialize};
const MAX_PRESET:usize=8<<20;
#[derive(Serialize,Deserialize)]
struct Preset{
    #[serde(rename="type")] kind:String,
    settings:Develop,
    #[serde(default,skip_serializing_if="Option::is_none")]
    camera:Option<camera::Recipe>,
    include:bool,
}
const SCHEMA:&str="MouseDraw Develop Rust 1";
#[derive(Clone,Copy)]
pub(super) enum RequestKind{Load,Save,Image(Format),PrintOpen,PrintSave,Separate}
enum Intent{Load,Save(Preset),Image(Format),PrintOpen,PrintSave(fx::icc::Profile),Separate(fx::icc::Settings,bool)}
enum Finished{Read(Preset),Saved(PathBuf),Print(fx::icc::Profile)}
#[derive(Default)]
pub(in crate::filters) struct Transfer{
    intent:Option<Intent>,ticket:Option<Ticket<Finished>>,
    include:bool,
    format:Format,
    pub(super) note:String,
}
impl Transfer{
    pub(in crate::filters) fn busy(&self)->bool{self.intent.is_some()||self.ticket.is_some()}
}
fn read(path:PathBuf)->Result<Preset,String>{
    let file=std::fs::File::open(path).map_err(|e|e.to_string())?;
    let info=file.metadata().map_err(|e|e.to_string())?;
    if !info.is_file()||info.len()>MAX_PRESET as u64{return Err("显影预设需在 8 MB 以内".into())}
    let mut data=Vec::with_capacity(info.len() as usize);
    file.take(MAX_PRESET as u64+1).read_to_end(&mut data).map_err(|e|e.to_string())?;
    if data.len()>MAX_PRESET{return Err("显影预设已超过 8 MB".into())}
    let p:Preset=serde_json::from_slice(&data).map_err(|_|"显影预设格式有误")?;
    if p.kind!=SCHEMA||!p.include&&!p.settings.masks.is_empty(){return Err("此预设不是原生显影格式".into())}
    p.settings.validate()?;
    if p.camera.is_some_and(|c|!(-500..=500).contains(&c.compensation)){return Err("原片曝光补偿超限".into());}
    Ok(p)
}
pub(in crate::filters) fn write_new(mut path:PathBuf,ext:&str,write:impl FnOnce(&mut std::fs::File)->Result<(),String>)->Result<PathBuf,String>{
    if path.extension().is_none(){path.set_extension(ext);}
    if !path.extension().is_some_and(|v|v.eq_ignore_ascii_case(ext)||ext=="tiff"&&v.eq_ignore_ascii_case("tif")||ext=="icc"&&v.eq_ignore_ascii_case("icm")){
        return Err(format!("请选择 .{ext} 文件名"))
    }
    let folder=path.parent().filter(|dir|dir.is_absolute()).ok_or("请选择导出位置")?;
    let mut temp=tempfile::NamedTempFile::new_in(folder).map_err(|e|e.to_string())?;
    write(temp.as_file_mut())?;
    temp.as_file().sync_all().map_err(|e|e.to_string())?;
    temp.persist_noclobber(&path).map_err(|e|format!("导出失败，未覆盖同名文件（{}）",e.error))?;
    Ok(path)
}
fn preset(path:PathBuf,p:Preset)->Result<PathBuf,String>{
    p.settings.validate()?;
    if p.camera.is_some_and(|c|!(-500..=500).contains(&c.compensation)){return Err("原片曝光补偿超限".into());}
    let data=serde_json::to_vec(&p).map_err(|e|e.to_string())?;
    if data.len()>MAX_PRESET{return Err("显影预设已超过 8 MB".into())}
    write_new(path,"json",|file|file.write_all(&data).map_err(|e|e.to_string()))
}
fn image(path:PathBuf,(mut doc,job):(Document,Job),format:Format,budget:usize,ctx:&mousedraw_workset::Context)->Result<PathBuf,String>{
    doc.depth=Depth::Sixteen;
    fx::render(&doc,&job,budget,ctx)?.apply(&mut doc)?;
    let mut flat=Document::new(doc.width,doc.height,Depth::Sixteen)?;
    flat.active_mut().pixels=doc.active_layer().pixels.clone();
    flat.dpi=doc.dpi;
    let profile=fx::icc::Settings::read(&doc)?;
    let icc=mousedraw_interchange::ICC_KEY;
    if profile.embed&&profile.assigned.kind!=fx::icc::Kind::None{flat.assets.insert(icc.into(),profile.assigned.bytes()?);}
    let settings=Settings{format,depth:Some(Depth::Sixteen),paper:false,embed:flat.assets.contains_key(icc),..Default::default()};
    write_new(path,format.extension(),|file|{
        mousedraw_output::write(file,&flat,&settings,budget,ctx)?;
        ctx.checkpoint()
    })
}
impl Session{
    pub(super) fn transfer_raw(&mut self,d:&mut Desk,kind:RequestKind){
        let Op::Develop(v)=&self.step.op else{return};
        let camera=self.develop.recipe();
        let f=&mut self.develop.transfer;
        if f.busy(){return}
        let (intent,request)=match kind{
            RequestKind::Load=>(Intent::Load,Request::Open),
            RequestKind::PrintOpen=>(Intent::PrintOpen,Request::Open),
            RequestKind::PrintSave=>(Intent::PrintSave(self.develop.print.work.target.clone()),Request::SaveAs{name:"分色配置.icc".into()}),
            RequestKind::Separate=>(Intent::Separate(self.develop.print.work.clone(),!self.develop.print.flatten),Request::SaveAs{name:"原稿显影-CMYK.tiff".into()}),
            RequestKind::Save=>{
                let mut settings=(**v).clone();
                if !f.include{settings.masks.clear()}
                let p=Preset{kind:SCHEMA.into(),settings,camera,include:f.include};
                (Intent::Save(p),Request::SaveAs{name:"显影预设.json".into()})
            }
            RequestKind::Image(format)=>(Intent::Image(format),Request::SaveAs{name:format!("原稿显影.{}",format.extension())}),
        };
        f.note="请选择文件".into();f.intent=Some(intent);d.requests.push(request)
    }
    pub(super) fn receive_raw(&mut self,d:&mut Desk){
        let Some(result)=self.develop.transfer.ticket.as_mut().and_then(Ticket::try_take)else{return};
        self.develop.transfer.ticket=None;
        self.develop.transfer.note=match result{
            Ok(Finished::Print(profile))=>{self.develop.print.imported(profile);"已载入 CMYK 配置文件".into()}
            Ok(Finished::Read(mut p))=>{
                if !p.include&&let Op::Develop(v)=&self.step.op{p.settings.masks=v.masks.clone()}
                self.develop.record(self.step.clone(),false);
                let applied=if let Some(r)=p.camera&&let Some(s)=&mut self.develop.sensor{
                    s.request(r);s.desired==r
                }else{p.camera.is_none()};
                self.step.op=Op::Develop(Arc::new(p.settings));
                self.develop.reset_selection();self.invalidate();
                if applied{"已导入显影预设".into()}else{"已导入显影参数，当前图层无法使用其中的相机设置。".into()}
            }
            Ok(Finished::Saved(path))=>{
                if d.android{d.requests.push(Request::Share(path))}
                "已导出".into()
            }
            Err(e)=>e
        }
    }
}
impl Desk{
    pub(in crate::filters) fn raw_file(&mut self,event:&Event)->bool{
        let Some(panel)=self.filters.panel.as_mut()else{return false};
        let path=match (&panel.develop.transfer.intent,event){
            (Some(Intent::Load|Intent::PrintOpen),Event::Open(p))=>Some(p.clone()),
            (Some(Intent::Save(_)|Intent::Image(_)|Intent::PrintSave(_)|Intent::Separate(..)),Event::SavePath(p))=>p.clone(),
            (Some(_),Event::OpenCancelled)=>None,
            _=>return false
        };
        let intent=panel.develop.transfer.intent.take().unwrap();
        let Some(path)=path else{panel.develop.transfer.note="已取消选择".into();return true};
        let submit=||->Result<_,String>{
            let mut budget=if matches!(intent,Intent::Separate(..)){72usize<<20}else{32usize<<20};
            let payload=if matches!(intent,Intent::Image(_)|Intent::Separate(..)){
                let doc=self.editor.doc();
                let (job,_)=panel.job(doc)?;
                budget=budget.saturating_add(job.working_bytes(doc,Quality::Final)?);
                Some((doc.clone(),job))
            }else{None};
            self.resources.queue()?.submit(Priority::Background,budget,move|ctx|{
                ctx.checkpoint()?;
                match intent{
                    Intent::Load=>read(path).map(Finished::Read),
                    Intent::PrintOpen=>print::import(path).map(Finished::Print),
                    Intent::PrintSave(p)=>{
                        let data=p.bytes()?;
                        write_new(path,"icc",|file|file.write_all(&data).map_err(|e|e.to_string())).map(Finished::Saved)
                    }
                    Intent::Separate(settings,alpha)=>{
                        let (mut doc,job)=payload.ok_or("没有原稿")?;
                        doc.depth=Depth::Sixteen;
                        fx::render(&doc,&job,budget,ctx)?.apply(&mut doc)?;
                        write_new(path,"tiff",|file|fx::icc::write_cmyk(file,&doc,&settings,alpha,ctx)).map(Finished::Saved)
                    }
                    Intent::Save(p)=>preset(path,p).map(Finished::Saved),
                    Intent::Image(format)=>image(path,payload.ok_or("没有原稿")?,format,budget,ctx).map(Finished::Saved),
                }
            })
        };
        let result=submit();
        let f=&mut panel.develop.transfer;
        match result{Ok(t)=>{f.ticket=Some(t);f.note="正在处理文件".into()},Err(e)=>f.note=e}
        true
    }
}

impl Panel{
    pub(super) fn presets(&mut self,ui:&mut Ui,v:&mut Develop,request:&mut Option<RequestKind>){
        ui.horizontal_wrapped(|ui|{
            ui.strong("显影预设");
            ui.checkbox(&mut self.transfer.include,"导出包含蒙版");
        });
        ui.horizontal_wrapped(|ui|{
            if ui.button("导入 JSON…").clicked(){*request=Some(RequestKind::Load)}
            if ui.button("导出 JSON…").clicked(){*request=Some(RequestKind::Save)}
        });
        ui.weak("原生显影预设仅保存参数和可选局部蒙版，不包含原稿像素。");
        ui.separator();
        let presets=[
            ("自然",Light{contrast:9.,highlights:-25.,shadows:12.,texture:8.,vibrance:12.,..Default::default()}),
            ("暖调人像",Light{temperature:14.,tint:4.,exposure:0.18,highlights:-22.,shadows:18.,clarity:-13.,..Default::default()}),
            ("冷色风景",Light{temperature:-8.,contrast:22.,highlights:-37.,vibrance:23.,clarity:15.,dehaze:8.,..Default::default()}),
            ("柔和高调",Light{exposure:0.43,shadows:17.,contrast:-16.,blacks:11.,texture:-4.,saturation:-7.,..Default::default()}),
            ("黑白层次",Light{contrast:20.,highlights:-34.,shadows:24.,texture:14.,saturation:-100.,..Default::default()}),
        ];
        for (name,light) in presets{
            if ui.add_sized([ui.available_width(),36.],egui::Button::new(name)).clicked(){
                *v=Develop{light,masks:std::mem::take(&mut v.masks),..Default::default()};
            }
        }
    }
    pub(super) fn export_strip(&mut self,ui:&mut Ui,ready:bool,request:&mut Option<RequestKind>){
        let format=&mut self.transfer.format;
        let label=|f:Format|if f==Format::Png{"PNG 16 位"}else{"TIFF 16 位"};
        let print=&mut self.print;
        let press=print.work.target.kind==fx::icc::Kind::Print;
        egui::ComboBox::from_id_salt("develop-format").width(127.).selected_text(if print.cmyk{"CMYK TIFF 16 位"}else{label(*format)}).show_ui(ui,|ui|{
            for f in [Format::Png,Format::Tiff]{
                if ui.selectable_label(!print.cmyk&&*format==f,label(f)).clicked(){*format=f;print.cmyk=false}
            }
            if ui.add_enabled(press,egui::Button::new("CMYK TIFF 16 位").selected(print.cmyk))
                .on_hover_text("请先在分色面板导入双向 CMYK ICC").clicked(){print.cmyk=true}
        });
        if ui.add_enabled(ready,egui::Button::new("导出…")).on_hover_text("导出显影结果，不含预览叠加").clicked(){
            *request=Some(if print.cmyk&&press{RequestKind::Separate}else{RequestKind::Image(*format)})
        }
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn presets_roundtrip_and_never_overwrite_existing_files(){
        let dir=tempfile::tempdir().unwrap();
        let path=dir.path().join("tone.json");
        let settings=Develop{sharpen:89.,..Default::default()};
        let p=||Preset{kind:SCHEMA.into(),settings:settings.clone(),camera:Some(camera::Recipe{compensation:40,..Default::default()}),include:false};
        preset(path.clone(),p()).unwrap();
        assert!(preset(path.clone(),p()).is_err());
        let saved=read(path.clone()).unwrap();
        assert_eq!(saved.settings,settings);
        assert_eq!(saved.camera.unwrap().compensation,40);
        let old=dir.path().join("without-camera.json");
        let mut raw=serde_json::to_value(p()).unwrap();
        raw.as_object_mut().unwrap().remove("camera");
        std::fs::write(&old,serde_json::to_vec(&raw).unwrap()).unwrap();
        assert!(read(old).unwrap().camera.is_none());
    }
}
