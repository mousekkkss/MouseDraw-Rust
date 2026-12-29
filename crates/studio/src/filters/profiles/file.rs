use super::*;
use std::{io::{Read,Write},path::PathBuf};

#[derive(Clone,Copy)]
pub(super) enum Field{Assigned,Destination,Proof}
impl Field{
    fn get(self,m:&mut Draft)->&mut Profile{
        match self{Self::Assigned=>&mut m.assigned,Self::Destination=>&mut m.destination,Self::Proof=>&mut m.options.target}
    }
}
enum RequestFile{Read(Field),Save(Profile)}
enum Done{Read(Field,Profile),Saved(PathBuf)}
#[derive(Default)]
pub(super) struct Transfer{pending:Option<RequestFile>,task:Option<Ticket<Done>>}
impl Transfer{
    pub(super) fn busy(&self)->bool{self.pending.is_some()||self.task.is_some()}
}
fn read(path:PathBuf,role:Field)->Result<Done,String>{
    let file=std::fs::File::open(&path).map_err(|e|e.to_string())?;
    let info=file.metadata().map_err(|e|e.to_string())?;
    if !info.is_file()||info.len()>icc::MAX_BYTES as u64{return Err("ICC 文件不得超过 8 MiB".into())}
    let mut data=Vec::with_capacity(info.len() as usize);
    file.take(icc::MAX_BYTES as u64+1).read_to_end(&mut data).map_err(|e|e.to_string())?;
    let name=path.file_stem().and_then(|p|p.to_str()).unwrap_or("自定 ICC");
    let profile=Profile::import(data.into(),name)?;
    if profile.kind.print()&&!matches!(role,Field::Proof){return Err("请将 CMYK 配置文件用于校样，工作空间需要 RGB 配置文件".into())}
    Ok(Done::Read(role,profile))
}
fn save(path:PathBuf,p:&Profile)->Result<Done,String>{
    let bytes=p.bytes()?;
    super::super::develop::write_new(path,"icc",|file|file.write_all(&bytes).map_err(|e|e.to_string())).map(Done::Saved)
}
impl Desk{
    pub(in crate::filters) fn icc_file(&mut self,event:&Event)->bool{
        let Some(panel)=self.filters.profiles.panel.as_mut()else{return false};
        let transfer=&mut panel.transfer;
        let path=match (&transfer.pending,event){
            (Some(RequestFile::Read(_)),Event::Open(p))=>Some(p.clone()),
            (Some(RequestFile::Save(_)),Event::SavePath(p))=>p.clone(),
            (Some(_),Event::OpenCancelled)=>None,
            _=>return false,
        };
        let request=transfer.pending.take().unwrap();
        let Some(path)=path else{panel.note="已取消选择".into();return true};
        let submit=self.resources.queue().and_then(|q|q.submit(Priority::Background,48<<20,move|ctx|{
            ctx.checkpoint()?;
            match request{RequestFile::Read(role)=>read(path,role),RequestFile::Save(data)=>save(path,&data)}
        }));
        match submit{Ok(task)=>transfer.task=Some(task),Err(e)=>panel.note=e}
        true
    }
}
impl Panel{
    pub(super) fn receive_file(&mut self,d:&mut Desk){
        let Some(done)=self.transfer.task.as_mut().and_then(Ticket::try_take)else{return};
        self.transfer.task=None;
        match done{
            Ok(Done::Read(field,p))=>{*field.get(&mut self.draft)=p;self.note="已载入配置文件".into();self.invalidate()}
            Ok(Done::Saved(path))=>{
                if d.android{d.requests.push(Request::Share(path))}
                self.note="已导出 ICC".into()
            }
            Err(e)=>self.note=e
        }
    }
    pub(super) fn picker(&mut self,ui:&mut Ui,d:&mut Desk,field:Field){
        let title=match field{Field::Assigned=>"指定 RGB 配置文件",Field::Destination=>"目标 RGB 空间",Field::Proof=>"校样配置文件"};
        let selected=field.get(&mut self.draft);
        let paper=matches!(field,Field::Proof);
        ui.horizontal_wrapped(|ui|{
            ui.label(title);
            ui.weak(if selected.kind.print(){"CMYK"}else{"RGB"});
        });
        ui.horizontal_wrapped(|ui|{
            let width=(ui.available_width()-92.).max(90.);
            egui::ComboBox::from_id_salt(title).width(width).selected_text(selected.label()).show_ui(ui,|ui|{
                let mut choice=|kind:Kind|{
                    if ui.selectable_label(selected.kind==kind,kind.name()).clicked(){*selected=Profile::builtin(kind)}
                };
                if matches!(field,Field::Assigned){choice(Kind::None)}
                if paper{choice(Kind::Coated)}
                for kind in Kind::RGB{choice(kind)}
                ui.separator();
                for p in [&self.initial.assigned,&self.initial.target]{
                    if matches!(p.kind,Kind::Custom|Kind::Print)&&(paper||!p.kind.print())&&ui.selectable_label(*selected==*p,p.label()).clicked(){
                        *selected=p.clone()
                    }
                }
            });
            if icon(ui,Icon::Upload,"导入 ICC 或 ICM",false,33.).clicked(){
                self.transfer.pending=Some(RequestFile::Read(field));
                self.note="请选择 RGB 或 CMYK 配置文件".into();d.requests.push(Request::Open)
            }
            if !matches!(selected.kind,Kind::None|Kind::Coated)&&icon(ui,Icon::Download,"导出 ICC",false,33.).clicked(){
                self.transfer.pending=Some(RequestFile::Save(selected.clone()));
                self.note="请选择导出位置".into();
                d.requests.push(Request::SaveAs{name:"MouseDraw.icc".into()})
            }
        });
    }
}
