//! Device-only preference import is an explicit, two-step operation.
//! This picker never searches for a browser profile or enumerates folders.
use crate::{Desk,Event,Request,preferences::{ImportPreview,IMPORT_LIMIT,preview_import}};
use mousedraw_workset::{Priority,Ticket};
use std::{fs::File,io::Read,path::Path};

#[derive(Default)]
pub(super) struct Import{
    picking:bool,
    job:Option<Ticket<ImportPreview>>,
    preview:Option<ImportPreview>,
    groups:Vec<bool>,
    note:String,
}
impl Import{
    pub(super) fn cancel(&mut self)->bool{
        if let Some(t)=self.job.take(){t.cancel();}
        else if self.preview.take().is_none(){self.note.clear();return false;}
        self.groups.clear();
        self.note.clear();
        true
    }
    fn status(&mut self,ctx:&egui::Context){
        let Some(result)=self.job.as_mut().and_then(Ticket::try_take)else{return;};
        self.job=None;
        match result{
            Ok(preview)=>{
                self.note.clear();
                self.groups=vec![true;preview.groups.len()];
                self.preview=Some(preview);
            }
            Err(e)=>self.note=e,
        }
        ctx.request_repaint();
    }
}
fn read(path:&Path)->Result<ImportPreview,String>{
    if !path.extension().is_some_and(|e|e.eq_ignore_ascii_case("json")){
        return Err("请选择 JSON 格式的设备设置".into());
    }
    let file=File::open(path).map_err(|_|"无法打开所选设置文件")?;
    let meta=file.metadata().map_err(|_|"无法读取设置文件大小")?;
    if !meta.is_file()||meta.len()>IMPORT_LIMIT as u64{return Err("设置文件不可用或超过 128 KiB".into());}
    let mut data=Vec::with_capacity(meta.len()as usize+1);
    file.take(IMPORT_LIMIT as u64+1).read_to_end(&mut data).map_err(|_|"无法读取设置文件")?;
    if data.len()!=meta.len()as usize{return Err("文件在读取时已更改，请重新选择".into());}
    preview_import(&data)
}
impl Desk{
    pub(crate) fn preferences_file(&mut self,event:&Event)->bool{
        if !self.shell.import.picking{return false;}
        let path=match event{
            Event::Open(path)=>Some(path.clone()),
            Event::OpenCancelled=>None,
            _=>return false,
        };
        self.shell.import.picking=false;
        if self.shell.settings&&let Some(path)=path{
            match self.resources.queue().and_then(|q|q.submit(Priority::Interactive,4<<20,move|ctx|{
                ctx.checkpoint()?;let result=read(&path)?;ctx.checkpoint()?;Ok(result)
            })){
                Ok(task)=>self.shell.import.job=Some(task),
                Err(e)=>self.shell.import.note=e,
            }
        }
        self.context.request_repaint();
        true
    }
    pub(super) fn preferences_import_ui(&mut self,ui:&mut egui::Ui){
        let mut form=std::mem::take(&mut self.shell.import);
        form.status(ui.ctx());
        if let Some(preview)=form.preview.as_ref(){
            ui.strong("选择要应用的设置");
            ui.small("只替换勾选的项目，其他内容保持不变。");
            for ((name,details),enabled)in preview.groups.iter().zip(&mut form.groups){
                ui.checkbox(enabled,name.as_str());
                ui.indent(name,|ui|{ui.weak(details);});
            }
            let mut cancel=false;let mut apply=false;
            ui.horizontal_wrapped(|ui|{
                cancel=ui.button("取消导入").clicked();
                apply=ui.add_enabled(form.groups.iter().any(|v|*v),egui::Button::new("应用所选设置")).clicked();
            });
            if apply{
                match self.apply_preferences_import(preview,&form.groups){
                    Ok(())=>{
                        form=Import::default();
                        form.note="已应用所选设备设置".into();
                        self.context.request_repaint();
                    }
                    Err(e)=>form.note=e,
                }
            }else if cancel{form.cancel();}
        }else if form.job.is_some(){
            ui.horizontal(|ui|{ui.spinner();ui.label("正在检查设置…");if ui.button("取消").clicked(){form.cancel();}});
        }else{
            if ui.add_enabled(!form.picking,egui::Button::new("导入旧版设备设置…")).clicked(){
                form.note.clear();form.picking=true;self.requests.push(Request::Open);
            }
            ui.small("仅选择包含设备偏好的 JSON。先预览，再决定要导入的项目。");
        }
        if !form.note.is_empty(){ui.label(&form.note);}
        self.shell.import=form;
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn selected_file_is_bounded_and_cancel_keeps_the_device_unchanged(){
        let tmp=tempfile::tempdir().unwrap();
        let path=tmp.path().join("prefs.JSON");
        std::fs::write(&path,br#"{"md:padLayerStrip":false,"tapUndo":false}"#).unwrap();
        let preview=read(&path).unwrap();
        assert_eq!(preview.groups.len(),2);
        let mut desk=Desk::new(Default::default(),true,None);
        desk.shell.settings=true;
        desk.shell.layer_strip=true;
        desk.controls.tap_undo=true;
        desk.shell.import.preview=Some(preview);
        desk.shell.import.groups=vec![true,true];
        assert!(desk.shell.dismiss());
        assert!(desk.shell.settings && desk.shell.import.preview.is_none());
        assert!(desk.shell.layer_strip && desk.controls.tap_undo);
        assert!(desk.shell.import.groups.is_empty());
        File::create(&path).unwrap().set_len((IMPORT_LIMIT+1)as u64).unwrap();
        assert!(read(&path).is_err());
        let wrong=path.with_extension("mds");
        std::fs::write(&wrong,br#"{"padLayerStrip":false}"#).unwrap();
        assert!(read(&wrong).is_err());
    }

    #[test]
    fn failed_and_cancelled_pickers_are_consumed_once(){
        let mut desk=Desk::new(Default::default(),false,None);
        desk.shell.import.picking=true;
        assert!(desk.preferences_file(&Event::OpenCancelled));
        assert!(!desk.preferences_file(&Event::OpenCancelled));
        desk.shell.import.picking=true;
        assert!(desk.preferences_file(&Event::Open("ignored.json".into())));
        assert!(desk.shell.import.job.is_none());
        assert!(!desk.preferences_file(&Event::Open("ordinary.mds".into())));
    }
}
