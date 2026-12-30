//! A compact tablet view over the same worker, displacement field and local
//! mesh history as the full liquify editor. Nothing here rasterizes the layer.
use super::*;
use crate::{View,dock::chrome::glyph};
use egui::{Align2,FontId,Pos2,Vec2,Response};
mod surface;
mod toolbar;
#[cfg(test)]mod tests;

const BASE:C=C::from_rgb(39,40,43);
const TEXT:C=C::from_rgb(239,240,242);
const ACTIVE:C=C::from_rgb(100,192,255);

#[derive(Default)]
pub(super) struct Strip{
    advanced:bool,
    view:Option<View>,
    pan:Option<(Source,u64,Pos2)>,
    hold:Option<(f64,bool)>,
    confirm:bool,
    sizing:bool,
}
struct Layout{dock:Rect,settings:Rect,scale:f32}
impl Layout{
    fn new(screen:Rect)->Self{
        let scale=(screen.width()/720.).min(screen.height()/450.).clamp(1.,16./9.)
            .min((screen.width()-12.).max(1.)/335.).min((screen.height()-4.).max(1.)/165.);
        let dock=Rect::from_min_size(screen.center_bottom()+vec2(-167.5,-117.)*scale,vec2(335.,87.)*scale);
        let settings=Rect::from_min_size(screen.min+vec2(10.,10.)*scale,Vec2::splat(32.*scale));
        Self{dock,settings,scale}
    }
    fn blocked(&self,at:Pos2)->bool{self.dock.contains(at)||self.settings.contains(at)}
    fn top(&self,i:usize)->Rect{
        let starts=[0.,42.,74.,262.,295.,335.];
        Rect::from_min_max(self.dock.min+vec2(starts[i],1.)*self.scale,
            self.dock.min+vec2(starts[i+1],40.)*self.scale)
    }
    fn tool(&self,i:usize)->Rect{
        Rect::from_min_size(self.dock.min+vec2(3.+47.*i as f32,40.)*self.scale,vec2(47.,46.)*self.scale)
    }
}
impl Session{
    pub(in crate::filters) fn creative_liquid_open(&self,d:&Desk)->bool{
        d.creative_active()&&self.page==Page::Browser&&!self.nested&&!self.liquid.strip.advanced
            &&matches!(self.step.op,Op::Liquify(_))
    }
    pub(in crate::filters) fn creative_liquid(&mut self,d:&mut Desk,ctx:&Context)->Action{
        let Op::Liquify(old)=&self.step.op else{return Action::None};
        let mut model=(**old).clone();
        let panel=&mut self.liquid;
        if let Err(e)=panel.poll(d,&mut model){self.error=e;}
        let mut action=Action::None;
        egui::Modal::new("creative-liquify".into()).frame(Frame::NONE).backdrop_color(C::TRANSPARENT)
            .show(ctx,|ui|{
                let r=ui.allocate_exact_size(ctx.screen_rect().size(),Sense::hover()).0;
                let layout=Layout::new(r);
                let p=ui.painter();
                p.rect_filled(r,0.,C::from_rgb(59,60,63));
                let before=panel.compare(ui,&layout);
                let mut view=panel.strip.view.unwrap_or(d.view);
                if view.size!=d.view.size{view=d.view;}
                if view.rect!=r{view.layout(r);}
                if !panel.strip.confirm{
                    panel.key_bindings(ui,&mut model,d);
                    if let Err(e)=panel.process_input(d,ui,&mut view,&layout,&mut model){
                        self.error=e;
                    }
                }
                panel.strip.view=Some(view);
                if let Some(texture)=self.compare.texture(before){
                    surface::paper(ui,&view,texture,d.editor.doc().paper);
                    if !before{panel.cursor(ui,&layout,&view,&model);}
                }else{
                    ui.put(Rect::from_center_size(r.center(),Vec2::splat(32.)),egui::Spinner::new());
                }
                let available=self.output.editable()||model.grid().is_some_and(Grid::active)||panel.capture.is_some()||panel.queue.busy();
                if panel.toolbar(d,ui,&layout,&mut model,before,available&&self.error.is_empty()){
                    action=Action::Cancel;
                }
                if panel.strip.advanced{ctx.request_repaint();}
                let state=if !self.error.is_empty(){self.error.as_str()}
                    else if panel.strip.confirm{"正在完成液化…"}
                    else if before{"原图"}
                    else if panel.strip.sizing{""}
                    else if panel.capture.is_none()&&(panel.busy()||self.proof.is_some()){"正在更新预览…"}
                    else{""};
                if !state.is_empty(){
                    let center=r.center_top()+vec2(0.,36.*layout.scale);
                    let size=FontId::proportional(12.*layout.scale);
                    let label=ui.painter().layout(state.into(),size,TEXT,(r.width()-100.*layout.scale).max(40.));
                    let rect=Rect::from_center_size(center,label.size()+vec2(20.,10.));
                    ui.painter().rect_filled(rect,7.,C::from_black_alpha(172));
                    ui.painter().galley(rect.center()-label.size()*0.5,label,TEXT);
                }
            });
        if let Err(e)=panel.submit(d,&mut model){self.error=e;}
        if !self.error.is_empty(){panel.strip.confirm=false;}
        let dirty=panel.dirty&&self.proof.is_none();
        if dirty{panel.dirty=false;}
        let ready=panel.strip.confirm&&!self.changed&&!dirty&&!panel.busy()&&panel.capture.is_none()&&
            self.proof.is_none()&&self.cache.is_some();
        self.step.op=Op::Liquify(Arc::new(model));
        if dirty{
            self.invalidate();
            ctx.request_repaint();
        }
        if ready&&!matches!(action,Action::Cancel){
            self.liquid.strip.confirm=false;
            return if self.output.editable()||matches!(&self.step.op,Op::Liquify(m) if m.grid().is_some_and(Grid::active)){
                Action::Apply
            }else{Action::Cancel}
        }
        action
    }
}
