//! Selection loading from the same immutable planes as mask and channel tools.
use super::*;

fn group_coverage(d:&Document,work:Work<'_>)->Result<Selection,String>{
    let group=d.active;
    let mut isolated=d.clone();
    isolated.layers.retain(|row|row.id==group||d.inside(row.id,group));
    let root=isolated.active_mut();
    root.parent=None;
    root.clip=false;
    root.visible=true;
    mask::extract(&isolated,Input::new(Source::Merged,Component::Alpha),true,work)
}

fn vector_coverage(d:&Document,work:Work<'_>)->Result<Selection,String>{
    let (tiles,base)=mousedraw_canvas::vector_mask::get(d,d.active).ok_or("图层没有矢量蒙版")?;
    let mut snapshot=d.clone();
    let row=snapshot.active_mut();
    row.mask=Some(tiles.clone());
    row.mask_default=base;
    mask::extract(&snapshot,Input::new(Source::Mask(d.active),Component::Alpha),true,work)
}

impl Desk{
    pub(super) fn load_coverage(&mut self,mode:Mode,vector:bool){
        self.end_channel_edit();
        self.select_job(if vector{"载入矢量蒙版"}else{"载入图层组选区"},move|d,_,work|{
            let selected=if vector{vector_coverage(d,work)?}else{group_coverage(d,work)?};
            let combined=mask::combine(d.selection.as_ref(),&selected,mode,work.reserve(selected.bytes())?)?;
            Ok(Answer::Selection(Some(combined)))
        });
    }
    pub(crate) fn group_selection(&mut self){
        if self.selection_finish(){self.load_coverage(Mode::Replace,false);}
    }
    pub(crate) fn tray_load_selection(&mut self,ui:&mut Ui)->bool{
        let mut kind=None;
        ui.horizontal_wrapped(|ui|{
            ui.spacing_mut().interact_size.y=32.;
            ui::modes(ui,&mut self.selections.options.mode,32.);
            let d=self.editor.doc();
            if ui.button(if d.active_layer().group{"图层组"}else{"图层"}).clicked(){kind=Some(0);}
            let vector=mousedraw_canvas::vector_mask::get(d,d.active).is_some();
            let bitmap=d.active_layer().mask.is_some();
            if (bitmap||!vector)&&ui.add_enabled(bitmap,egui::Button::new("蒙版")).clicked(){kind=Some(1);}
            if vector&&ui.button("矢量蒙版").clicked(){kind=Some(2);}
            if self.selections.channels.edit.is_some()&&ui.button("当前通道").clicked(){kind=Some(3);}
        });
        let Some(kind)=kind else{return false;};
        self.finish_ink();
        if !self.selection_finish(){return false;}
        let doc=self.editor.doc();
        let mode=if doc.selection.is_some(){self.selections.options.mode}else{Mode::Replace};
        let id=doc.active;
        if kind==2||kind==0&&doc.active_layer().group{
            self.load_coverage(mode,kind==2);
        }else{
            let source=match kind{
                3=>{
                    let Some(c)=self.selections.channels.edit.as_ref()else{return false;};
                    Source::Channel(c.plane)
                }
                1=>Source::Mask(id),
                _=>Source::Layer(id),
            };
            self.load_source(Input::new(source,Component::Alpha),mode);
        }
        true
    }
}
