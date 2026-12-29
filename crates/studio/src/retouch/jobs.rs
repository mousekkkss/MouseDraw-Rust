//! A single completion path for an immutable repair request. Only a matching
//! revision, layer, mask, project and selection may consume its result.
use super::*;
use mousedraw_canvas::{Layer,Selection};
use mousedraw_filters::retouch::repair::{Output,Repaired};
pub(super) enum Publication{
    Select(Option<Selection>),
    Patch(Repaired,Option<Selection>),
    Content(Repaired,Output),
}
pub(super) struct Job{
    stamp:Stamp,
    label:&'static str,
    ticket:Ticket<Publication>,
}
pub(super) fn budget(d:&Desk)->usize{
    let mib=if d.low_memory(){72}else if d.android{206}else{594};
    (d.resources.limits.bytes()/2).min(mib<<20)
}
pub(super) fn install(d:&mut Document,output:Output,r:Repaired,label:&str)->Result<(),String>{
    if output==Output::Current{
        mousedraw_filters::retouch::editable(d)?;
        let mask=d.edit_mask;
        *d.active_mut().plane_mut(mask)=r.pixels;
        return Ok(())
    }
    let name=if output==Output::Duplicate{format!("{label} · 副本")}else{label.to_owned()};
    let mut l=Layer::empty(d.next_id(),name);
    let index=d.active_index().ok_or("目标图层已删除")?;
    let anchor=d.active_layer();
    let pos=if anchor.group{index}else{index+1};
    l.parent=if anchor.group{Some(anchor.id)}else{anchor.parent};
    l.pixels=r.pixels;
    d.active=l.id;d.edit_mask=false;
    d.layers.insert(pos,l);
    d.canonicalize()
}
impl Job{
    pub(super) fn submit(d:&Desk,label:&'static str,f:impl FnOnce(Document,usize,&mousedraw_workset::Context)->Result<Publication,String>+Send+'static)->Result<Self,String>{
        let stamp=Stamp::new(d);let doc=d.editor.doc().clone();
        let bytes=budget(d);
        let ticket=d.resources.queue()?.submit(Priority::Interactive,bytes,move|ctx|f(doc,bytes,ctx))?;
        Ok(Self{stamp,label,ticket})
    }
    pub(super) fn poll(&mut self,d:&mut Desk)->Option<Result<(),String>>{
        if !self.stamp.valid(d){self.ticket.cancel();return Some(Err("画布或活动图层已变化，已取消修复".into()))}
        let result=self.ticket.try_take()?;
        Some(result.and_then(|publication|{
            let previous=d.editor.doc().selection.clone();
            let mut changed=false;
            match publication{
                Publication::Select(next)=>{
                    d.editor.edit(self.label,|doc|{doc.selection=next;Ok(())})?;
                    changed=true;
                }
                Publication::Patch(r,None)|Publication::Content(r,Output::Current)=>{
                    d.editor.edit_plane(self.label,r.pixels,r.dirty)?;
                }
                Publication::Patch(r,Some(next))=>{
                    d.editor.edit(self.label,|doc|{
                        install(doc,Output::Current,r,self.label)?;
                        doc.selection=Some(next);Ok(())
                    })?;
                    changed=true;
                }
                Publication::Content(r,output)=>{
                    d.editor.edit(self.label,|doc|install(doc,output,r,self.label))?;
                }
            }
            if changed&&previous.is_some(){d.shell.last_selection=previous;}
            d.after_history();d.context.request_repaint();Ok(())
        }))
    }
    pub(super) fn cancel(&self){self.ticket.cancel()}
}
