use super::*;
use crate::{Event,Request};
use mousedraw_guides as guide;
use std::path::PathBuf;

pub(super) fn write_new(mut path:PathBuf,format:Format,ctx:&mousedraw_workset::Context,
    write:impl FnOnce(&mut std::fs::File)->Result<(),String>)->Result<PathBuf,String>{
    let suffix=format.suffix();
    if path.extension().is_none(){path.set_extension(suffix);}
    if !path.extension().is_some_and(|s|s.eq_ignore_ascii_case(suffix)){return Err(format!("请选择 .{suffix} 文件名"))}
    let folder=path.parent().filter(|p|p.is_absolute()).ok_or("请选择保存位置")?;
    let mut temp=tempfile::NamedTempFile::new_in(folder).map_err(|e|e.to_string())?;
    write(temp.as_file_mut())?;
    temp.as_file().sync_all().map_err(|e|e.to_string())?;
    ctx.checkpoint()?;
    temp.persist_noclobber(&path).map_err(|e|format!("无法导出，原有文件未覆盖（{}）",e.error))?;
    Ok(path)
}
pub(super) fn add_ruler(doc:&mut Document,p:&Plane)->Result<(),String>{
    let mut state=guide::State::load(doc)?;
    let map=p.transform()?;
    let center=map.map(Point::new(0.5,0.5)).ok_or("无法确定中心")?;
    let [a,b,_,d]=p.points;
    let (kind,handles)=match (map.vanishing(0),map.vanishing(1)){
        (Some(u),Some(v))=>(guide::Kind::Perspective2,if u.x<v.x{vec![u,v,center]}else{vec![v,u,center]}),
        (Some(v),None)|(None,Some(v))=>{
            let dir=if map.vanishing(0).is_some(){d-a}else{b-a};
            (guide::Kind::Perspective1,vec![v,v+dir.normalized()*(doc.width.min(doc.height)as f64/3.),center])
        }
        _=>(guide::Kind::Grid,vec![a,b]),
    };
    let step=p.grid/p.width;
    let end=map.map(Point::new(0.5+step.min(0.15),0.5)).ok_or("无法确定间距")?;
    let mut ruler=guide::Ruler::new(kind,doc.dimensions());
    ruler.name=format!("消失点 · {}",p.name.chars().take(69).collect::<String>());
    ruler.points=handles.into_iter().map(|v|guide::Point::new(v.x,v.y)).collect();
    ruler.color=p.color.clone();
    ruler.spacing=((end-center).len()*(step/0.15).max(1.)).clamp(1.,8192.);
    ruler.axes=[true,false,true];ruler.planes=[false,false,true];ruler.grid_snap=true;ruler.snap=true;
    if kind.class()==guide::Class::Special{
        for s in &mut state.rulers.items{if s.kind.class()==guide::Class::Special{s.snap=false}}
    }
    state.rulers.add(ruler)?;state.rulers.snap=true;state.rulers.grid=true;state.rulers.special=true;
    state.save(doc)
}
impl Panel{
    pub(super) fn export(&mut self,d:&mut Desk){
        if self.blocked(){return}
        if !self.history.edit.scene.book.items.iter().any(|p|p.visible){self.warning="请先显示一个平面".into();return}
        if !self.pending.is_empty(){self.warning="请先完成当前平面".into();return}
        self.intent=true;self.notice="请选择保存位置".into();
        d.requests.push(Request::SaveAs{name:format!("消失点.{}",self.format.suffix())})
    }
}
impl Desk{
    pub(crate) fn retouch_file(&mut self,event:&Event)->bool{
        if !self.retouch.plane.as_ref().is_some_and(|p|p.intent){return false}
        let path=match event{Event::SavePath(path)=>path.clone(),Event::OpenCancelled=>None,_=>return false};
        let mut panel=self.retouch.plane.take().unwrap();
        panel.intent=false;panel.notice.clear();
        if let Some(path)=path&&let Err(e)=panel.submit(self,Task::Export(path)){panel.warning=e}
        self.retouch.plane=Some(panel);
        true
    }
}
