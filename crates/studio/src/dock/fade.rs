//! Layer focus belongs to the open tab, never the drawing. The numeric
//! fade is a local preference. C183 only filters the layer list.
use super::*;
use crate::shell::Mode;
use std::collections::HashSet;
use egui::{Area, StrokeKind};

#[derive(Clone,Copy,Debug,PartialEq,Serialize,Deserialize)]
#[serde(transparent)]
pub(super) struct Fade(pub u8);
impl Default for Fade{fn default()->Self{Self(68)}}

impl Desk {
    pub(crate) fn layer_view_targets(&self)->&HashSet<u64>{self.dock.layers.selected_ids()}
    pub(crate) fn layer_view_fade(&self)->Option<u8>{
        (self.projects.current.layer_view&&!self.gallery.open&&!self.inspecting_mask()
            &&!self.selections.special_view()&&!self.geometry.active()&&!self.geometry.page_open()
            &&!self.filters.modal()&&!self.styles.modal()&&!self.scaling.modal()
            &&!self.paths_captured()&&!self.gradient.captured()&&!self.gradient.modal()
            &&!self.typography.modal()&&!self.edits.modal()&&!self.bucket.modal())
        .then(||self.dock.layout.fade.0.min(100))
    }
    pub(crate) fn toggle_layer_view(&mut self){
        self.projects.current.layer_view=!self.projects.current.layer_view;
        self.dock.fade_open=false;
        self.context.request_repaint();
    }
    pub(crate) fn end_layer_view(&mut self)->bool{
        if self.gallery.open||!self.projects.current.layer_view||self.editor.drawing()||self.paths.editing(){return false;}
        self.toggle_layer_view();true
    }
    fn layer_view_title(&self)->String{
        let doc=self.editor.doc();
        let count=self.selected_layers().len();
        let mut name=if count>1{format!("{count} 个图层")}else{doc.active_layer().name.clone()};
        if doc.edit_mask{name.push_str(" · 蒙版");}
        name
    }
    pub(crate) fn layer_view_badge(&mut self,ctx:&Context){
        if !self.projects.current.layer_view||self.gallery.open||self.focus||self.projects.modal()
            ||self.catalogue.studio||self.materials.modal()||self.shell.settings||self.close{return;}
        let frame=self.view.rect;
        if frame.width()<165.||frame.height()<95.{return;}
        let touch=self.shell.active_layout!=Mode::Desktop;
        let paused=self.layer_view_fade().is_none();
        let small=frame.width()<550.;
        let height=if touch{41.}else{32.};
        let width=(if paused&&!small{210.0_f32}else{178.} + if touch{10.}else{0.}).min(frame.width()-12.);
        let inset=if small{6.}else if touch{(frame.width()*0.07).clamp(14.,84.)}else{12.};
        let x=frame.left()+inset.min((frame.width()-width-6.).max(0.));
        let y=frame.bottom()-height-if touch&&frame.height()>200.{65.}else{12.};
        let badge=Rect::from_min_size(pos2(x,y),vec2(width,height));
        let fade=self.dock.layout.fade.0;
        let c=Chrome::from_visuals(&ctx.style().visuals);
        let open=self.dock.fade_open;
        Area::new("layer-view-status".into()).movable(false).fade_in(false)
            .fixed_pos(badge.min).default_size(badge.size()).constrain(false).show(ctx,|ui|{
                ui.set_min_size(badge.size());
                let body=cell(x,y,width-height,height);
                let toggle=ui.interact(body,ui.make_persistent_id("amount"),Sense::click());
                ui.painter().rect(badge,10.,c.sheet,Stroke::new(1.,c.edge),StrokeKind::Inside);
                if toggle.hovered(){ui.painter().rect_filled(body.shrink(1.),8.,c.hover);}
                glyph(ui,cell(x+4.,y,25.,height),Icon::Focus,16.,c.accent);
                label(ui,cell(x+31.,y,(body.width()-83.).max(24.),height),if paused&&small{"已暂停"}else if paused{"独立编辑已暂停"}else{"独立编辑"},12.,c.text);
                end(ui,cell(body.right()-57.,y,37.,height),&format!("{fade}%"),12.,c.accent);
                glyph(ui,cell(body.right()-20.,y,20.,height),if open{Icon::ChevronDown}else{Icon::ChevronUp},13.,c.sub);
                if toggle.on_hover_text("调节独立编辑淡化程度").clicked(){self.dock.fade_open=!open;}
                ui.painter().rect_filled(cell(body.right(),y+1.,1.,height-2.),0.,c.edge);
                if c.icon(ui,cell(body.right()+1.,y+1.,height-2.,height-2.),"退出独立编辑  Esc",Icon::X,16.,false).clicked(){self.toggle_layer_view();}
            });
        if self.dock.fade_open&&y>frame.top()+78.{
            let w=(if small{186.0_f32}else{214.0_f32}).min(frame.width()-12.);
            let p=cell(x.min(frame.right()-6.-w),y-78.,w,72.);
            Area::new("layer-view-control".into()).movable(false).fade_in(false)
                .fixed_pos(p.min).default_size(p.size()).constrain(false).show(ctx,|ui|{
                    ui.set_min_size(p.size());
                    ui.painter().rect(p,11.,c.sheet,Stroke::new(1.,c.edge),StrokeKind::Inside);
                    label(ui,cell(p.left()+11.,p.top()+5.,w-22.,24.),&self.layer_view_title(),12.,c.text);
                    let mut v=fade as f32/100.;
                    if crate::widgets::control(ui,cell(p.left()+9.,p.top()+32.,w-18.,31.),"淡化",&mut v,(0.,1.),"%",false).changed(){
                        self.dock.layout.fade.0=(v*100.).round().clamp(0.,100.)as u8;
                        ctx.request_repaint();
                    }
                });
            if ctx.input(|i|i.pointer.any_pressed()&&i.pointer.interact_pos().is_some_and(|q|!badge.contains(q)&&!p.contains(q))){self.dock.fade_open=false;}
        }
    }
}
