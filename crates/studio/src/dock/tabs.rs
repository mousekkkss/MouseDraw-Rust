//! The three stacks retain their own selection. Docked and detached
//! views share document state, clipboard, history and the same tools.
use super::*;
use crate::shell::Mode;
#[derive(Clone,Copy,Debug,PartialEq,Eq,Serialize,Deserialize)]
pub(super) enum Tab{
    Color,Gradients,Patterns,Swatches,
    Adjust,Library,Info,Properties,
    Layers,Channels,Paths,
}
use Tab::*;
impl Tab{
    pub(super) fn group(self)->Group{
        match self{
            Color|Gradients|Patterns|Swatches=>Group::Color,
            Adjust|Library|Info|Properties=>Group::Properties,
            Layers|Channels|Paths=>Group::Layers,
        }
    }
    pub(super) fn title(self)->&'static str{
        match self{
            Color=>"颜色",Gradients=>"渐变",Patterns=>"图案",Swatches=>"色板",
            Adjust=>"调整",Library=>"库",Info=>"信息",Properties=>"属性",
            Layers=>"图层",Channels=>"通道",Paths=>"路径"
        }
    }
}
impl Group{
    pub(super) fn tabs(self)->&'static [Tab]{
        match self{
            Self::Color=>&[Color,Gradients,Patterns,Swatches],
            Self::Properties=>&[Adjust,Library,Info,Properties],
            Self::Layers=>&[Layers,Channels,Paths],
        }
    }
    pub(super) fn index(self)->usize{
        match self{Self::Color=>0,Self::Properties=>1,Self::Layers=>2}
    }
}
#[derive(Clone,Debug,PartialEq,Serialize,Deserialize)]
pub(super) struct Tabs([Tab;3]);
impl Default for Tabs{
    fn default()->Self{Self([Color,Properties,Layers])}
}
impl Tabs{
    pub(super) fn current(&self,g:Group)->Tab{
        let t=self.0[g.index()];
        if g==t.group(){t}else{Self::default().0[g.index()]}
    }
    pub(super) fn select(&mut self,t:Tab){self.0[t.group().index()]=t;}
}
impl Dock{
    pub(super) fn choose(&mut self,t:Tab){
        self.focus=t.group();
        if self.focus!=Group::Layers{
            self.layout.hidden[self.focus.index()]=false;
            self.layout.solo=false;
        }
        self.layout.tabs.select(t);
    }
    pub(super) fn tab_header(&mut self,ui:&mut Ui,r:Rect,group:Group,open:bool,c:Chrome)->f32{
        let mut x=r.left();
        let space=(r.width()-6.).max(0.);
        let active=self.layout.tabs.current(group);
        let total=group.tabs().iter().map(|&t|if t==Library{32.}else{44.}).sum::<f32>();
        let fit=(space/total).clamp(0.,1.);
        for &t in group.tabs(){
            let w=if t==Library{32.}else{44.}*fit;
            let tab=cell(x,r.top(),w,HEADER);
            let hit=ui.interact(tab,ui.make_persistent_id(t.title()),Sense::click());
            if open&&t==active{
                ui.painter().rect_filled(tab,0.,c.edge);
                ui.painter().rect_filled(cell(x+1.,r.top()+1.,w-2.,HEADER-1.),0.,c.sheet);
                ui.painter().rect_filled(cell(x+1.,r.top(),w-2.,2.),0.,c.accent);
            }else if hit.hovered(){ui.painter().rect_filled(tab,0.,c.hover);}
            center(ui,tab,t.title(),12.,if active==t{c.text}else{c.sub});
            if crate::widgets::double(&hit){self.toggle(group,open);}
            else if hit.clicked(){self.choose(t);ui.ctx().request_repaint();}
            x+=w;
        }
        x
    }
    pub(super) fn upper_pane(&mut self,ui:&mut Ui,d:&mut Desk,r:Rect,c:Chrome,g:Group){
        let t=self.layout.tabs.current(g);
        match t{
            Color|Swatches=>self.colors.show(ui,d,r,c,t==Swatches,&mut self.layout.colors),
            Gradients=>d.docked_gradients(ui,r),
            Patterns=>d.docked_patterns(ui,r),
            Library=>d.materials.docked(ui,r),
            Adjust=>self.docked_adjustments(ui,d,r,c),
            _=>self.properties.show(ui,d,r,c,t==Info,&mut self.pending),
        }
    }
    pub(super) fn lower_pane(&mut self,ui:&mut Ui,d:&mut Desk,r:Rect,c:Chrome){
        match self.layout.tabs.current(Group::Layers){
            Channels=>d.docked_channels(ui,r),
            Paths=>d.docked_paths(ui,r),
            _=>self.layers.show(ui,d,r,c,&mut self.pending),
        }
    }
    pub(super) fn docked_adjustments(&mut self,ui:&mut Ui,d:&mut Desk,r:Rect,c:Chrome){
        let mut sheet=section(ui,"adjustments-tab",r.shrink2(vec2(6.,4.)));
        let blocked=d.editor.drawing()||d.editor.doc().edit_mask||d.filters.modal()||d.edits.modal();
        egui::ScrollArea::vertical().id_salt("adjustments-grid").auto_shrink([false,false]).show(&mut sheet,|ui|{
            for (name,choices)in [
                ("明度与对比度", &[(84,"亮度 / 对比度",Icon::Sun),(78,"色阶",Icon::SlidersHorizontal),
                    (79,"曲线",Icon::Spline),(85,"曝光度",Icon::Contrast)][..]),
                ("颜色", &[(86,"自然饱和度",Icon::Droplets),(80,"色相 / 饱和度",Icon::Palette),
                    (81,"色彩平衡",Icon::SlidersHorizontal),(82,"黑白",Icon::Moon),
                    (87,"照片滤镜",Icon::Image),(88,"通道混合器",Icon::Blend),(89,"颜色查找",Icon::Grid2X2)][..]),
                ("创意", &[(83,"反相",Icon::FlipHorizontal),(90,"色调分离",Icon::Layers),
                    (91,"阈值",Icon::CircleDashed),(92,"渐变映射",Icon::ArrowLeftRight),
                    (93,"可选颜色",Icon::Pipette),(94,"匹配颜色",Icon::Copy),(95,"替换颜色",Icon::PaintBucket)][..]),
            ]{
                let (header,_)=ui.allocate_exact_size(vec2(ui.available_width(),23.),Sense::hover());
                label(ui,header.shrink2(vec2(4.,0.)),name,11.8,c.sub);
                let cols=((ui.available_width()/35.).floor()as usize).clamp(2,9);
                for items in choices.chunks(cols){
                    let (row,_)=ui.allocate_exact_size(vec2(ui.available_width(),34.),Sense::hover());
                    let w=(row.width()/cols as f32).min(41.);
                    for (i,&(code,hint,symbol))in items.iter().enumerate(){
                        let area=cell(row.left()+i as f32*w,row.top(),w-2.,32.);
                        let hit=ui.interact(area,ui.make_persistent_id(code),if blocked{Sense::hover()}else{Sense::click()});
                        let hover=hit.hovered()&&!blocked;
                        ui.painter().rect_filled(area,4.,if hover{c.hover}else{c.mist});
                        let ink=if blocked{c.grip}else if hover{c.accent}else{c.text};
                        if code==78{
                            for (n,h)in [4.,9.,13.,8.,16.,10.].into_iter().enumerate(){
                                ui.painter().rect_filled(cell(area.center().x-8.+n as f32*3.,area.center().y+8.-h,2.,h),0.,ink);
                            }
                        }else{glyph(ui,area,symbol,17.,ink);}
                        if hit.on_hover_text(format!("新建调整图层 · {hint}")).clicked(){self.pending=Some(Jump::Tone(code));}
                    }
                }
            }
        });
    }
}

pub(super) enum Jump{Command(u16),Tone(u16),EditFill,EditStyle}
impl Desk{
    pub(crate) fn dock_tab_menu(&mut self, ui: &mut Ui) {
        for (i, tabs) in [
            [Layers, Channels, Paths].as_slice(),
            &[Color, Swatches, Gradients, Patterns],
            &[Properties, Adjust, Info, Library],
        ].into_iter().enumerate() {
            if i != 0 { ui.separator(); }
            for &tab in tabs {
                let group = tab.group();
                let current = self.panel && self.shell.options.rail
                    && self.dock.layout.tabs.current(group) == tab
                    && (group == Group::Layers || (!self.dock.layout.solo
                        && !self.dock.layout.hidden[group.index()]));
                let title = if tab == Library { "素材面板" } else { tab.title() };
                if ui.selectable_label(current, title).clicked() {
                    self.shell.options.rail = true;
                    self.panel = true;
                    self.dock.choose(tab);
                    ui.close_menu();
                    self.context.request_repaint();
                }
            }
        }
    }
    pub(crate) fn dock_paths_selected(&self)->bool{
        self.panel&&self.shell.active_layout==Mode::Desktop&&!self.focus
            &&self.dock.layout.tabs.current(Group::Layers)==Paths
    }
    pub(crate) fn dock_library_selected(&self)->bool{
        self.panel&&self.shell.active_layout==Mode::Desktop&&!self.focus
            &&!self.dock.layout.solo&&!self.dock.layout.hidden[1]
            &&self.dock.layout.tabs.current(Group::Properties)==Library
    }
    // Some commands need the dock selection, including all selected
    // layers. Dispatch only after the panel has returned ownership.
    pub(super) fn finish_dock(&mut self,mut dock:Dock){
        let jump=dock.pending.take();
        self.dock=dock;
        match jump{
            Some(Jump::Command(code))=>{self.run_command(code);}
            Some(Jump::Tone(code))=>self.new_tone_layer(code),
            Some(Jump::EditStyle)=>{self.layer_style();}
            Some(Jump::EditFill)=>{self.gradient_command(0);}
            None=>{}
        }
    }
}
impl Dock{
    pub(crate) fn show_layers(&mut self)->bool{
        let switch=self.layout.tabs.current(Group::Layers)!=Layers;
        self.choose(Layers);
        switch
    }
}
#[cfg(test)]
impl Desk{
    pub(crate) fn dock_example(&mut self,name:&str){
        self.panel=true;
        let tabs=match name{
            "dock-gradients"=>[Gradients,Adjust,Paths],
            "dock-patterns"=>{
                self.materials.fixture_docked(&self.context);
                [Patterns,Library,Channels]
            }
            _=>[Swatches,Info,Layers],
        };
        for t in tabs{self.dock.choose(t);}
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn each_group_restores_its_tab_and_migrates_early_preferences(){
        let initial=serde_json::from_str::<Layout>(r#"{"swatches":true,"info":true}"#).unwrap().validated();
        assert_eq!(initial.tabs.0,[Swatches,Info,Layers]);
        let mut dock=Dock{layout:initial,..Default::default()};
        for t in [Adjust,Gradients,Channels]{dock.choose(t);}
        let saved=serde_json::to_string(&dock.layout).unwrap();
        let reopened=serde_json::from_str::<Layout>(&saved).unwrap().validated();
        assert_eq!(reopened.tabs.0,[Gradients,Adjust,Channels]);
        assert!(!saved.contains("swatches"));
        assert!(dock.show_layers());
        assert!(!dock.show_layers());
        assert_eq!(dock.layout.tabs.0,[Gradients,Adjust,Layers]);
    }
    #[test]
    fn collapsed_panels_open_on_selection_and_foreign_tabs_fall_back(){
        let mut dock=Dock::default();
        dock.layout.solo=true;
        dock.layout.hidden=[true;2];
        dock.choose(Patterns);
        assert_eq!(dock.layout.hidden,[false,true]);
        assert!(!dock.layout.solo);
        dock.layout.tabs=Tabs([Info,Paths,Gradients]);
        for group in [Group::Color,Group::Properties,Group::Layers]{
            assert_eq!(dock.layout.tabs.current(group).group(),group);
        }
    }
    #[test]
    fn f7_goes_back_to_layers_then_hides_the_stack(){
        let mut d=Desk::new(Default::default(),false,None);
        d.choose_layout(Mode::Desktop);
        d.shell.active_layout=Mode::Desktop;
        d.panel=true;
        d.dock.choose(Channels);
        assert!(d.run_command(316));
        assert!(d.panel);
        assert_eq!(d.dock.layout.tabs.current(Group::Layers),Layers);
        assert!(d.run_command(316));assert!(!d.panel);
    }
}
