use super::*;
use Entry as E;

const GROUPS:[&str;8]=["常用","文件","编辑","图像","图层","滤镜","视图","窗口"];

pub(super) fn tools(d:&Desk)->Vec<Entry>{
    std::iter::once(285)
        .chain(strip::TOOLS.iter().map(|&(id,_)|id)
            .filter(|id|!matches!(*id,259|260|276|285|319|347)))
        .chain(243..=246).filter(|&code|d.supports_command(code))
        .map(|code|E::tool(d,code)).collect()
}

impl Desk{
    pub(super) fn pad_menu(&mut self,ui:&mut Ui,page:Page){
        match page{
            Page::Tools=>{
                self.tray_grid(ui,"全部工具",&tools(self),5,false);
                ui.separator();
                self.touch_links(ui);
            }
            Page::Selection=>{
                if self.tray_load_selection(ui){self.shell.tray.close();}
                let items=strip::SELECT.iter().map(|&id|E::tool(self,id)).collect::<Vec<_>>();
                self.tray_grid(ui,"创建选区",&items,4,false);
                ui.separator();
                self.tray_list(ui,176..=208);
                self.tray_list(ui,171..=175);
            }
            Page::View=>{
                let doc=self.editor.doc();
                ui.weak(format!("{} × {} px   {:.0} DPI   RGB {} 位   {:.0}°",doc.width,doc.height,doc.dpi,
                    if doc.depth==Depth::Eight{8}else{16},self.view.radians.to_degrees()));
                ui.horizontal_wrapped(|ui|{
                    ui.spacing_mut().interact_size.y=34.;
                    let state=self.projects.current.status(self.editor.unsaved());
                    if ui.button(format!("保存 · {state}")).clicked(){self.tray_run(Action::Command(6));}
                    if ui.button("局域网同步").clicked(){self.tray_run(Action::Command(22));}
                    if ui.button("多工程").clicked(){self.tray_run(Action::Manage);}
                });
                if !self.message.is_empty(){ui.label(&self.message);}
                self.tray_list(ui,[8,209,210,211,212,213,214,215,216,217,218,219,220,221,222,225,228,229,230,235,236,237,238]);
                self.tray_list(ui,13..=21);
            }
            Page::Actions=>{
                let n=if ui.available_width()<280.{4}else{6};
                let gap=5.;
                let width=(ui.available_width()-gap*(n-1)as f32)/n as f32;
                let c=color(ui);
                let (_,tabs)=ui.allocate_space(vec2(ui.available_width(),73.));
                for (i,name) in GROUPS.iter().enumerate(){
                    let r=cell(tabs.left()+(i%n)as f32*(width+gap),tabs.top()+(i/n)as f32*39.,width,34.);
                    let hot=i==self.shell.tray.category;
                    let hit=ui.interact(r,Id::new(("pad-group",i)),Sense::click());
                    if hot||hit.hovered(){ui.painter().rect_filled(r,5.,if hot{c.pink}else{c.hover});}
                    center(ui,r,name,13.,if hot{c.accent}else{c.text});
                    if hit.clicked(){self.shell.tray.category=i;}
                }
                ui.separator();
                match self.shell.tray.category{
                    1=>{
                        self.tray_list(ui,1..=10);
                        for (label,id) in [("导出图层","exportLayers"),("批量导出","batchExport"),("导出设置","exportSettings")]{
                            self.tray_row(ui,label,"",Action::Export(id));
                        }
                        self.tray_row(ui,"历史版本","",Action::Versions);
                        self.tray_list(ui,11..=25);
                    }
                    2=>self.tray_list(ui,26..=55),
                    3=>self.tray_list(ui,56..=99),
                    4=>self.tray_list(ui,109..=170),
                    5=>{
                        self.tray_list(ui,[319,320,321,284,79,77,78]);
                        self.tray_list(ui,373..=379);
                    }
                    6=>self.tray_list(ui,209..=242),
                    7=>{
                        self.tray_row(ui,"界面布局","",Action::Layout);
                        self.tray_row(ui,"素材库","",Action::Materials);
                        self.tray_row(ui,"悬浮参考图","",Action::Reference);
                        self.tray_list(ui,[318,347,313,314,315,316,317,354,401,322,323,324,325,22,23,24,25]);
                    }
                    _=>{
                        self.touch_links(ui);
                        self.tray_row(ui,"搜索命令","",Action::Shortcuts);
                        self.tray_list(ui,[26,27,1,2,3,6,9,10]);
                        self.tray_row(ui,"批量导出","",Action::Export("batchExport"));
                        self.tray_row(ui,"历史版本","",Action::Versions);
                        self.tray_list(ui,[60,61,62,64,66,79,230,225,228,229,284,354,401,22,23,24,25]);
                    }
                }
            }
            _=>{}
        }
    }
    fn touch_links(&mut self,ui:&mut Ui){
        use Icon as I;
        let tools_target=if self.shell.tray.is(Page::Actions){
            E::new("工具箱",I::LayoutGrid,Action::Page(Page::Tools))
        }else{E::new("操作",I::Wrench,Action::Page(Page::Actions))};
        self.tray_grid(ui,"面板快捷入口",&[
            tools_target,E::new("选区工具",I::Lasso,Action::Page(Page::Selection)),
            E::new("自由变换",I::MousePointer2,Action::Transform),E::cmd("滤镜",I::SlidersHorizontal,319),
            E::new("画布视图",I::Maximize,Action::Page(Page::View)),E::new("素材库",I::Library,Action::Materials),
            E::cmd("NovelAI",I::Sparkles,318),E::cmd("精修框",I::ScanLine,347),
            E::new("界面布局",I::Tablet,Action::Layout),E::new("参考图",I::Image,Action::Reference),
            E::cmd("笔刷设置",I::Settings2,313),E::cmd("工作台设置",I::Settings,23),
        ],4,false);
        if self.shell.active_layout!=Mode::Sketch{
            ui.horizontal_wrapped(|ui|{
                ui.spacing_mut().interact_size.y=34.;
                if ui.button(if self.controls.left_handed{"工具条移到左侧"}else{"工具条移到右侧"}).clicked(){self.tray_run(Action::TraySide);}
                if ui.button(if self.shell.options.footer{"隐藏底栏"}else{"显示底栏"}).clicked(){self.tray_run(Action::ToggleFooter);}
            });
        }
        if matches!(self.shell.active_layout,Mode::Tablet|Mode::Sketch){
            self.tray_row(ui,"创作浮条","",Action::Creative);
        }
        ui.collapsing("快捷操作栏",|ui|self.shortcut_bar(ui,true));
    }
    fn tray_list(&mut self,ui:&mut Ui,codes:impl IntoIterator<Item=u16>){
        for code in codes{
            if !self.supports_command(code){continue;}
            self.tray_row(ui,self.shortcuts.title(code),&self.shortcuts.label(code),Action::Command(code));
        }
    }
    fn tray_row(&mut self,ui:&mut Ui,title:&str,key:&str,action:Action){
        let (r,hit)=ui.allocate_exact_size(vec2(ui.available_width(),34.),Sense::click());
        let c=color(ui);
        let item=Entry::new("",Icon::Menu,action);
        let active=item.active(self);
        let on=item.enabled(self);
        if active||hit.hovered()&&on{
            ui.painter().rect_filled(r,6.,if active{c.pink}else{c.hover});
        }
        let room=if key.is_empty(){0.}else{(9.*key.len()as f32+14.).min(r.width()*0.48)};
        let ink=if !on{c.grip}else if active{c.accent}else{c.text};
        label(ui,cell(r.left()+8.,r.top(),(r.width()-16.-room).max(1.),r.height()),title,13.,ink);
        if room>0.{end(ui,cell(r.right()-room,r.top(),room-6.,r.height()),key,12.,c.sub);}
        if on&&hit.clicked(){self.tray_run(action);}
    }
}
