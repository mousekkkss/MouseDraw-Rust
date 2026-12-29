use super::*;
use crate::dock::chrome::popup;
fn presets(d:&Desk,ui:&mut Ui,g:&mut Gradient,r:&mut Ramp,compact:bool)->bool{
    let c=widgets::color(ui);
    let mut open=false;
    let (area,_)=ui.allocate_exact_size(vec2(if compact{92.}else{146.},32.),Sense::hover());
    let arrow=cell(area.right()-24.,area.top(),24.,32.);
    c.field(ui,area);
    let strip=cell(area.left()+5.,area.top()+5.,area.width()-30.,22.);
    g.strips.paint(d,ui,strip,r);
    let edit=ui.interact(strip,ui.make_persistent_id("ramp-workbench"),Sense::click());
    if edit.on_hover_text("渐变编辑器").clicked(){open=true;}
    let show=c.icon(ui,arrow,"选择渐变",Icon::ChevronDown,14.,false);
    if show.clicked(){g.files.load(d);}
    popup(ui,"gradient-presets-popup",&show,|ui|{
        ui.set_width(238.);
        if ui.button("渐变编辑器…").clicked(){open=true;ui.close_menu();}
        let bank=&g.files;
        let total=bank.builtins.len()+bank.library.len();
        egui::ScrollArea::vertical().max_height(308.).show_rows(ui,29.,total,|ui,rows|{
            for i in rows{
                let ramp=if i<bank.builtins.len(){&bank.builtins[i]}else{&bank.library[i-bank.builtins.len()]};
                let (r2,res)=ui.allocate_exact_size(vec2(230.,29.),Sense::click());
                if res.hovered(){ui.painter().rect_filled(r2,4.,c.hover);}
                g.strips.paint(d,ui,cell(r2.left()+4.,r2.top()+4.,106.,21.),ramp);
                label(ui,cell(r2.left()+118.,r2.top(),109.,29.),&ramp.name,12.,c.text);
                if res.clicked(){*r=ramp.clone();ui.close_menu();}
            }
        });
    });
    open
}
impl Gradient{
    fn bar(&mut self,d:&mut Desk,ui:&mut Ui)->Option<u16>{
        let placed=d.shell.active_layout==crate::shell::Mode::Desktop;
        let space=ui.available_width();
        let compact=placed&&space<1030.;
        let tiny=compact&&space<755.;
        let side=if compact{27.}else{33.};
        ui.spacing_mut().item_spacing.x=if compact{3.}else{6.};
        ui.spacing_mut().combo_width=78.;
        let before=self.settings.layer;
        controls::combo(ui,"destination",if compact{79.}else{90.},&mut self.settings.layer,&[(false,"像素"),(true,"渐变图层")]);
        if before!=self.settings.layer{
            self.handles=None;self.bypass=None;self.create_new=false;self.focus=None;self.adjustment=None;
            if self.active_layer(d){self.acquire(d);}
            self.overlay.clear();
        }
        let mut recipe=self.adjustment.as_ref().filter(|v|v.target.matches(d)).map_or_else(||self.current(d),|v|v.recipe.clone());
        let prior=recipe.clone();
        let q=&mut recipe.spec;
        let mut edit=presets(d,ui,self,&mut q.ramp,compact);
        let mut arm=false;let mut create_layer=false;
        if !tiny{
            ui.scope(|ui|{
                ui.spacing_mut().item_spacing.x=2.;
                self.strips.shapes(ui,&mut q.kind,side);
            });
        }else{
            controls::combo(ui,"kind",72.,&mut q.kind,&[(Kind::Linear,"线性"),(Kind::Radial,"径向"),(Kind::Angle,"角度"),(Kind::Reflected,"对称"),(Kind::Diamond,"菱形")]);
        }
        if icon(ui,Icon::ArrowLeftRight,"反向",q.reverse,side).clicked(){q.reverse^=true;}
        if !tiny||space>486.{
            controls::opacity(ui,if compact{"不透明度"}else{"渐变不透明度"},&mut recipe.opacity,if compact{156.}else{210.});
        }
        if tiny{
            ui.menu_button("选项",|ui|{
                if ui.button("渐变编辑器…").clicked(){edit=true;ui.close_menu();}
                if space<=486.{controls::opacity(ui,"不透明度",&mut recipe.opacity,220.);}
                controls::mode(ui,&mut recipe.blend,129.);
                if q.ramp.style==Type::Solid{controls::method(ui,&mut q.ramp.method);}
                crate::workbench::check(ui,&mut q.dither,"仿色");
                crate::workbench::check(ui,&mut self.settings.handles,"显示控制点");
                crate::workbench::check(ui,&mut recipe.clip,"剪贴到下方图层");
                if ui.button("新建渐变填充图层").clicked(){create_layer=true;ui.close_menu();}
                if ui.button("下一笔新建渐变图层").clicked(){self.create_new=true;self.settings.layer=true;arm=true;ui.close_menu();}
            });
        }else{
            if self.settings.layer{
                if icon(ui,Icon::Plus,"下一次拖动新建渐变图层",self.create_new,side).clicked(){
                    self.create_new^=true;self.adjustment=None;arm=true;self.overlay.clear();
                }
                if icon(ui,Icon::Layers,"新建渐变填充图层",false,side).clicked(){create_layer=true;}
                crate::workbench::check(ui,&mut recipe.clip,"剪贴");
            }
            controls::mode(ui,&mut recipe.blend,if compact{92.}else{123.});
            if q.ramp.style==Type::Solid{controls::method(ui,&mut q.ramp.method);}
            crate::workbench::check(ui,&mut q.dither,"仿色");
            if icon(ui,if self.settings.handles{Icon::Eye}else{Icon::EyeOff},"显示渐变控制柄",self.settings.handles,side).clicked(){self.settings.handles^=true;}
        }
        if arm{self.settings.update(&recipe);}
        if recipe!=prior{
            if recipe.destination==Destination::Edit&&!self.create_new{
                self.overlay.request(d,recipe.clone(),None);
                self.adjustment=Some(Handles{target:Target::new(d),recipe});
            }else{self.settings.update(&recipe);}
        }
        if !ui.input(|i|i.pointer.any_down())&&let Some(p)=self.adjustment.take(){
            if p.target.matches(d)&&!d.edits.modal(){
                self.settings.update(&p.recipe);
                d.commit_gradient(p.recipe,None);self.overlay.hold=true;
            }else{self.overlay.clear();}
        }
        if create_layer{Some(104)}else if edit{Some(105)}else{None}
    }
}
impl Desk{
    pub fn gradient_options(&mut self,ui:&mut Ui){
        let mut g=std::mem::take(&mut self.gradient);
        let edit=ui.add_enabled_ui(!self.edits.modal()&&!g.modal()&&!g.captured(),|ui|g.bar(self,ui)).inner;
        self.gradient=g;
        if let Some(code)=edit{self.gradient_command(code);}
    }
}
