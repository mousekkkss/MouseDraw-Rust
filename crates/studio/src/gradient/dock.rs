//! Compact gradient browser. Skip off-screen rows before sampling a ramp.
use super::*;
use crate::dock::chrome::section;

impl Desk{
    pub(crate) fn docked_gradients(&mut self,ui:&mut Ui,r:Rect){
        let mut ui=section(ui,"quick-gradients",r.shrink2(vec2(6.,4.)));
        let mut g=std::mem::take(&mut self.gradient);
        g.files.load(self);
        let c=widgets::color(&ui);
        let mut choice=None;
        let mut open=false;
        egui::ScrollArea::vertical().auto_shrink([false,false]).show(&mut ui,|ui|{
            let stock=&g.files.builtins[..];
            for (category,presets)in [("自定义",&g.files.library[..]),("基础",&stock[..6]),("天空",&stock[6..12]),("色彩",&stock[12..22]),("杂色",&stock[22..])]{
                if presets.is_empty(){continue;}
                let id=ui.make_persistent_id(category);
                let mut folded=ui.data(|m|m.get_temp::<bool>(id)).unwrap_or_default();
                let width=ui.available_width();
                let (header,hit)=ui.allocate_exact_size(vec2(width,25.),Sense::click());
                if hit.clicked(){folded=!folded;ui.data_mut(|m|m.insert_temp(id,folded));}
                if hit.hovered(){ui.painter().rect_filled(header,2.,c.hover);}
                glyph(ui,cell(header.left(),header.top(),22.,25.),if folded{Icon::ChevronRight}else{Icon::ChevronDown},12.,c.sub);
                label(ui,cell(header.left()+23.,header.top(),width-24.,25.),category,12.,c.text);
                if folded{continue;}
                let cols=(((width-8.)/45.).floor()as usize).max(1);
                let pitch=(width-8.)/cols as f32;
                let rows=presets.len().div_ceil(cols);
                let (area,_)=ui.allocate_exact_size(vec2(width,rows as f32*30.),Sense::hover());
                if !ui.is_rect_visible(area){continue;}
                let start=((ui.clip_rect().top()-area.top())/30.).floor().max(0.)as usize;
                let end=(((ui.clip_rect().bottom()-area.top())/30.).ceil()as usize).min(rows);
                for row in start..end{
                    for (col,preset) in presets[row*cols..].iter().take(cols).enumerate(){
                        let rect=cell(area.left()+6.+col as f32*pitch,area.top()+row as f32*30.+1.,pitch-4.,26.);
                        let response=ui.interact(rect,id.with((row,col)),Sense::click());
                        g.strips.paint(self,ui,rect.shrink(2.),preset);
                        let selected=*g.settings.ramp==*preset;
                        ui.painter().rect_stroke(rect,3.,Stroke::new(1.,if selected||response.hovered(){c.accent}else{c.edge}),StrokeKind::Inside);
                        if response.clicked(){choice=Some(preset.clone());open=crate::widgets::double(&response);}
                        response.on_hover_text(format!("{} · 选择后在画布拖动",preset.name));
                    }
                }
            }
        });
        self.gradient=g;
        if let Some(ramp)=choice{
            self.pick_docked_gradient(ramp);
            if open{self.gradient_command(105);}
        }
    }
    fn pick_docked_gradient(&mut self,ramp:Ramp){
        if self.gradient.modal()||self.gradient.captured()||self.edits.modal(){return}
        self.gradient_command(270);
        if self.input.extra!=Some(270){return}
        let g=&mut self.gradient;
        g.settings.ramp=Arc::new(ramp);
        g.create_new=g.settings.layer&&effect::gradient(self.editor.doc().active_layer());
        g.focus=None;g.adjustment=None;g.bypass=None;g.overlay.clear();
    }
}
