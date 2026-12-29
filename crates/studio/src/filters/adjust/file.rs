use super::*;
use std::io::{Read,Write};
use tone::{Cube,MAX_CUBE_BYTES};

enum Intent{Open,Save(Arc<Cube>)}
enum ResultFile{Read(Cube),Saved(PathBuf)}
#[derive(Default)]
pub(in crate::filters) struct Transfer{
    intent:Option<Intent>,
    ticket:Option<Ticket<ResultFile>>,
    message:String,
}
impl Transfer{
    pub(in crate::filters) fn busy(&self)->bool{self.intent.is_some()||self.ticket.is_some()}
}
fn load(path:PathBuf)->Result<Cube,String>{
    let file=std::fs::File::open(&path).map_err(|e|e.to_string())?;
    let metadata=file.metadata().map_err(|e|e.to_string())?;
    if !metadata.is_file()||metadata.len()>MAX_CUBE_BYTES as u64{return Err("请选择 32 MB 以内的三维 CUBE 文件".into())}
    let mut text=String::with_capacity(metadata.len() as usize);
    file.take(MAX_CUBE_BYTES as u64+1).read_to_string(&mut text).map_err(|e|e.to_string())?;
    let base=path.file_stem().and_then(|s|s.to_str()).unwrap_or("导入查找表");
    Cube::read(&text,base)
}
fn save(mut path:PathBuf,c:&Cube)->Result<PathBuf,String>{
    if path.extension().is_none(){path.set_extension("cube");}
    if !path.extension().is_some_and(|s|s.eq_ignore_ascii_case("cube")){return Err("请使用 .cube 文件名".into())}
    let parent=path.parent().filter(|p|p.is_absolute()).ok_or("请选择系统文件夹")?;
    let mut temp=tempfile::NamedTempFile::new_in(parent).map_err(|e|e.to_string())?;
    let bytes=c.write()?;
    temp.write_all(bytes.as_bytes()).and_then(|_|temp.as_file().sync_all()).map_err(|e|e.to_string())?;
    temp.persist_noclobber(&path).map_err(|e|format!("未覆盖已有文件，导出失败（{}）",e.error))?;
    Ok(path)
}
impl Desk{
    pub fn filter_file(&mut self,event:&Event)->bool{
        if self.raw_file(event)||self.icc_file(event)||self.liquid_file(event){return true}
        let Some(panel)=self.filters.adjust.as_mut()else{return false};
        let f=&mut panel.transfer;
        let path=match (&f.intent,event){
            (Some(Intent::Open),Event::Open(p))=>Some(p.clone()),
            (Some(Intent::Save(_)),Event::SavePath(p))=>p.clone(),
            (Some(_),Event::OpenCancelled)=>None,
            _=>return false
        };
        let request=f.intent.take().unwrap();
        if let Some(path)=path{
            let task=self.resources.queue().and_then(|q|q.submit(Priority::Background,48<<20,move|ctx|{
                ctx.checkpoint()?;
                match request{Intent::Open=>load(path).map(ResultFile::Read),Intent::Save(c)=>save(path,&c).map(ResultFile::Saved)}
            }));
            match task{Ok(t)=>f.ticket=Some(t),Err(msg)=>f.message=msg}
        }else{f.message="已取消选择".into()}
        true
    }
}
impl Panel{
    pub(super) fn cube_buttons(&mut self,ui:&mut Ui,d:&mut Desk){
        if let Some(c)=&self.model.cube{ui.label(format!("{} · {} 阶",c.name,c.size));}
        else{ui.weak("内置暖色查找。可导入 2 到 100 阶三维 CUBE。");}
        let state=&mut self.transfer;
        ui.add_enabled_ui(!state.busy(),|ui|{
            ui.horizontal_wrapped(|ui|{
                if ui.button("导入 CUBE…").clicked(){
                    state.intent=Some(Intent::Open);state.message="请选择查找表".into();d.requests.push(Request::Open)
                }
                if let Some(c)=&self.model.cube&&ui.button("导出 CUBE…").clicked(){
                    state.intent=Some(Intent::Save(c.clone()));state.message="请选择导出位置".into();
                    d.requests.push(Request::SaveAs{name:"MouseDraw.cube".into()})
                }
                if self.model.cube.is_some()&&ui.button("恢复内置").clicked(){self.model.cube=None}
            });
        });
        if !state.message.is_empty(){ui.label(&state.message);}
    }
    pub(super) fn receive_cube(&mut self,d:&mut Desk){
        let Some(done)=self.transfer.ticket.as_mut().and_then(Ticket::try_take)else{return};
        self.transfer.ticket=None;
        match done{
            Ok(ResultFile::Read(c)) if self.model.command==89=>{
                self.history.record(self.model.clone());
                self.model.cube=Some(Arc::new(c));self.transfer.message="已载入 16 位查找表".into();
                self.restart(false)
            }
            Ok(ResultFile::Read(_))=>self.transfer.message="调整类型已变化，未替换查找表".into(),
            Ok(ResultFile::Saved(path))=>{
                self.transfer.message="已导出 CUBE".into();
                if d.android{d.requests.push(Request::Share(path))}
            }
            Err(e)=>self.transfer.message=e,
        }
    }
}
