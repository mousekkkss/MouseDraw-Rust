use super::*;
use crate::{Event,Request};
use std::{path::PathBuf,io::{Read,Write}};

enum Intent{Open(Grid),Save(Liquify)}
enum ResultFile{Mesh(Liquify),Written(PathBuf)}
#[derive(Default)]
pub(super) struct Transfer{
    pub note:String,intent:Option<Intent>,ticket:Option<Ticket<ResultFile>>,
}
impl Transfer{
    pub(super) fn busy(&self)->bool{self.intent.is_some()||self.ticket.is_some()}
}
fn load(path:PathBuf,current:&Grid,ctx:&mousedraw_workset::Context)->Result<Liquify,String>{
    let mut bytes=vec![];
    std::fs::File::open(path).map_err(|e|e.to_string())?.take(lq::FILE_LIMIT as u64+1)
        .read_to_end(&mut bytes).map_err(|e|e.to_string())?;
    ctx.checkpoint()?;
    let mut model=Liquify::import(&bytes)?;
    let fit=current.fit(model.grid().ok_or("网格未解码")?,ctx)?;
    model.set_grid(fit);Ok(model)
}
impl Panel{
    pub(super) fn file(&mut self,d:&mut Desk,model:&Liquify,save:bool){
        if self.busy()||self.capture.is_some(){return}
        let Some(grid)=model.grid()else{return};
        let (intent,request)=if save{
            (Intent::Save(model.clone()),Request::SaveAs{name:"液化.mdmesh".into()})
        }else{(Intent::Open(grid.clone()),Request::Open)};
        self.transfer.intent=Some(intent);self.transfer.note="请选择文件".into();d.requests.push(request);
    }
    pub(super) fn poll_file(&mut self,d:&mut Desk,model:&mut Liquify)->Result<(),String>{
        let Some(result)=self.transfer.ticket.as_mut().and_then(Ticket::try_take)else{return Ok(())};
        self.transfer.ticket=None;
        self.transfer.note=match result{
            Ok(ResultFile::Mesh(new))=>{
                self.history.push(model.clone(),&new,d.android);
                *model=new;self.dirty=true;"已载入网格".into()
            }
            Ok(ResultFile::Written(path))=>{
                if d.android{d.requests.push(Request::Share(path));}
                "已导出网格".into()
            }
            Err(e)=>{self.transfer.note.clear();return Err(e)}
        };
        Ok(())
    }
}
impl Desk{
    pub(in crate::filters) fn liquid_file(&mut self,event:&Event)->bool{
        let Some(p)=self.filters.panel.as_mut()else{return false};
        let f=&mut p.liquid.transfer;
        let path=match (&f.intent,event){
            (Some(Intent::Open(_)),Event::Open(p))=>Some(p.clone()),
            (Some(Intent::Save(_)),Event::SavePath(p))=>p.clone(),
            (Some(_),Event::OpenCancelled)=>None,
            _=>return false
        };
        let intent=f.intent.take().unwrap();
        let Some(path)=path else{f.note="已取消文件选择".into();return true};
        let job=self.resources.queue().and_then(|q|q.submit(Priority::Background,78<<20,move|ctx|{
            ctx.checkpoint()?;
            match intent{
                Intent::Open(grid)=>load(path,&grid,ctx).map(ResultFile::Mesh),
                Intent::Save(model)=>{
                    let bytes=model.export()?;ctx.checkpoint()?;
                    crate::filters::develop::write_new(path,"mdmesh",|out|out.write_all(&bytes).map_err(|e|e.to_string())).map(ResultFile::Written)
                }
            }
        }));
        match job{Ok(t)=>f.ticket=Some(t),Err(e)=>f.note=e}
        true
    }
}
