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
    /// The mode controls and the source buttons stay above the scrolling tools.
    /// Tapping a source still loads its coverage with the chosen combine mode.
    pub(crate) fn tray_load_selection(&mut self,ui:&mut Ui)->bool{
        use crate::dock::chrome::{cell,center};
        use egui::{Align,Id,Layout,UiBuilder};
        let c=widgets::color(ui);
        let r=ui.available_rect_before_wrap();
        let gap=if r.width()<235.{2.}else{5.};
        let sources=(r.width()*0.36).min(113.);
        let side=((r.width()-sources-5.*gap)/4.).min(r.height()).clamp(1.,40.);
        let y=r.center().y-side/2.;
        let mut modes=ui.new_child(UiBuilder::new().id_salt("selection-modes")
            .max_rect(cell(r.left(),y,4.*side+3.*gap,side)).layout(Layout::left_to_right(Align::Center)));
        modes.spacing_mut().item_spacing.x=gap;
        ui::modes(&mut modes,&mut self.selections.options.mode,side);

        let d=self.editor.doc();
        let bitmap=d.active_layer().mask.is_some();
        let vector=mousedraw_canvas::vector_mask::get(d,d.active).is_some();
        let layer=if d.active_layer().group{"图层组"}else{"图层"};
        let mask=if !bitmap&&vector{2}else{1};
        let mut kind=None;
        for (i,(name,source,enabled,active)) in [
            (layer,0,true,!d.edit_mask),("蒙版",mask,bitmap||vector,d.edit_mask)
        ].into_iter().enumerate(){
            let rect=cell(r.right()-sources+i as f32*sources/2.,y,sources/2.,side);
            let hit=ui.interact(rect,Id::new(("pad-selection-source",i)),Sense::click());
            let fill=if enabled&&hit.hovered(){c.hover}else if active{c.selected}else{c.field};
            let corners=if i==0{egui::CornerRadius{nw:5,sw:5,ne:0,se:0}}
                else{egui::CornerRadius{nw:0,sw:0,ne:5,se:5}};
            ui.painter().rect_filled(rect,corners,fill);
            let font=((rect.width()-3.)/name.chars().count() as f32).clamp(9.,13.);
            center(ui,rect,name,font,if enabled{c.text}else{c.sub.gamma_multiply(0.64)});
            let hint=match source{0=>"从图层载入选区",1=>"从蒙版载入选区",_=>"从矢量蒙版载入选区"};
            if enabled&&hit.on_hover_text(hint).clicked(){kind=Some(source);}
        }
        kind.is_some_and(|source|self.load_tray_source(source))
    }

    // Extra sources belong in the Layer page rather than widening the header.
    pub(crate) fn tray_selection_sources(&mut self,ui:&mut Ui)->bool{
        let d=self.editor.doc();
        let width=ui.available_width();
        if mousedraw_canvas::vector_mask::get(d,d.active).is_some()
            &&ui.add_sized([width,43.],egui::Button::new("矢量蒙版")).clicked(){
            return self.load_tray_source(2);
        }
        self.selections.channels.edit.is_some()
            &&ui.add_sized([width,43.],egui::Button::new("当前通道")).clicked()
            &&self.load_tray_source(3)
    }

    fn load_tray_source(&mut self,kind:u8)->bool{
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
