//! A name rail is local to the sketch workspace and the current document.
//! Neither expanding it nor a temporary split screen changes dock preferences.
use super::*;
use crate::dock::Jump;

impl Sketch {
    fn named(&self,d:&Desk,s:Rect)->bool{
        self.expanded==Some(d.projects.current.key)
            && d.shell.active_layout==Mode::Sketch && !d.creative_active()
            && s.width()-d.shell.window_width()>=465.
            && (!d.brush_open&&!d.shell.palette || s.width()-Self::name_width(s)>=320.)
    }

    fn name_width(s:Rect)->f32{
        if s.width()<580. {180.}
        else {(s.width()*0.28).round().clamp(184.,246.)}
    }

    pub(in crate::dock::layers) fn area(&self,d:&Desk,s:Rect)->Rect {
        let named=self.named(d,s);
        let base=if s.width()<580.{54.}else{69.};
        let w=if named {Self::name_width(s)}else{base};
        let x=if d.controls.left_handed {s.left()}else{s.right()-w};
        let start=if named&&!d.projects.tabs.is_empty(){100.}else{54.};
        let h=(55.+(d.editor.doc().layers.len()+1) as f32*(base-3.))
            .min((s.height()-start-11.).max(42.));
        cell(x,s.top()+start,w,h)
    }
}

impl Desk {
    pub(crate) fn sketch_show_strip(&self,s:Rect)->bool{
        if self.panel || !self.shell.options.rail || !self.shell.layer_strip {return false;}
        if !self.brush_open && !self.shell.palette {return true;}
        // Never squeeze the shelf into the rail's hit targets. A separate,
        // pinned or manually positioned window keeps its own coordinates.
        s.width()>=374. && self.shell.options.tools && !self.shell.options.pinned
            && !self.creative_active() && !self.focus
            && (!self.brush_open||!self.catalogue.pinned)
            && (!self.shell.palette||self.dock.colors.sketch_attached())
    }

    pub(crate) fn sketch_strip_bounds(&self,s:Rect)->Rect {
        self.dock.layers.sketch.area(self,s)
    }

    pub(crate) fn sketch_names_visible(&self)->bool {
        if self.dock.layers.sketch.expanded.is_none(){return false;}
        let s=self.context.screen_rect();
        self.sketch_show_strip(s)&&self.dock.layers.sketch.named(self,s)
    }

    pub(crate) fn toggle_sketch_names(&mut self){
        let expand=!self.panel&&!self.sketch_names_visible();
        self.shell.tray.close();
        self.panel=false;
        self.shell.layer_strip=true;
        self.shell.options.rail=true;
        self.brush_open=false;
        self.shell.palette=false;
        self.dock.layers.cancel_sketch_controls();
        self.dock.layers.sketch.expanded=expand.then_some(self.projects.current.key);
        self.context.request_repaint();
    }

    #[cfg(test)]
    pub(crate) fn sketch_strip_example(&mut self,card:bool){
        self.sketch_layer_example(false);
        self.dock.layers.sketch.expanded=Some(self.projects.current.key);
        if !card { self.dock.layers.drop_card(); }
    }
}

impl LayerPanel {
    pub(in crate::dock::layers) fn sketch_strip_header(
        &mut self,ui:&mut Ui,d:&mut Desk,r:Rect,c:Chrome,pending:&mut Option<Jump>
    ){
        if !self.sketch.named(d,ui.ctx().screen_rect()) {
            self.sketch_add_button(ui,d,r,c);
            return;
        }
        let w=r.width()/5.;
        let slot=|i:usize| cell(r.left()+w*i as f32,r.top(),w,r.height());
        self.sketch_add_button(ui,d,slot(0),c);
        for (i,(label,icon)) in [
            ("新建调整图层",Icon::Contrast),
            ("图层独立编辑",Icon::Focus),
            ("建立图层组",Icon::FolderPlus),
            ("完整图层面板",Icon::Layers),
        ].into_iter().enumerate(){
            let rect=slot(i+1);
            #[cfg(test)]
            ui.data_mut(|m|m.insert_temp(egui::Id::new(("sketch-rail",label)),rect));
            let hit=c.icon(ui,rect,label,icon,18.,i==1 && d.projects.current.layer_view);
            if i==0{
                Self::adjustment_menu(ui,&hit,pending);
                if hit.clicked()||pending.is_some(){
                    self.drop_card();
                    d.brush_open=false;
                    d.shell.palette=false;
                }
                continue;
            }
            if !hit.clicked(){continue;}
            self.drop_card();
            d.brush_open=false;
            d.shell.palette=false;
            match i {
                1=>d.toggle_layer_view(),
                2=>self.run(d,Action::Group),
                _=>{
                    self.sketch.expanded=None;
                    self.options_open=false;
                    d.panel=true;
                }
            }
            d.context.request_repaint();
        }
    }
}
