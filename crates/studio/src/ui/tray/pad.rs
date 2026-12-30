use super::*;
use Entry as E;
mod selection;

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
                let columns=if ui.ctx().screen_rect().width()<=760.{4}else{5};
                self.tray_grid(ui,"全部工具",&tools(self),columns,false);
                ui.separator();
                self.touch_links(ui);
            }
            Page::Selection=>{
                if self.tray_load_selection(ui){self.shell.tray.close();}
                let items=strip::SELECT.iter().map(|&id|E::tool(self,id)).collect::<Vec<_>>();
                self.tray_grid(ui,"创建选区",&items,4,false);
                ui.separator();
                self.pad_selection_actions(ui);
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
                self.zoom_presets(ui);
                self.tray_list(ui,209..=242);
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
                self.pad_actions(ui);
            }
            _=>{}
        }
    }
    fn zoom_presets(&mut self,ui:&mut Ui){
        ui.horizontal_wrapped(|ui|{
            ui.spacing_mut().interact_size.y=32.;
            for value in [5,10,15,25,50,66,100,150,200,400] {
                let current=(self.view.zoom*self.ppp*100.).round() as i32;
                if ui.selectable_label(current==value,format!("{value}%")).clicked() {
                    let p = self.view.rect.center();
                    self.view.gesture(p,p,value as f32/100./self.ppp/self.view.zoom,0.);
                    self.shell.tray.close();
                }
            }
        });
    }

    fn source_action(&mut self,ui:&mut Ui){
        if self.has_embedded_source(){
            self.action_cards(ui,&[E::new("另存内嵌原件",Icon::Download,Action::Export("sourceOriginal"))]);
        }
    }
    fn pad_actions(&mut self,ui:&mut Ui){
        use Icon as I;
        match self.shell.tray.category{
            1=>{
                self.tray_list(ui,1..=10);
                self.action_cards(ui,&[
                    E::new("导出图层",I::Layers,Action::Export("exportLayers")),
                    E::new("批量导出",I::Images,Action::Export("batchExport")),
                    E::new("导出首选项",I::Settings2,Action::Export("exportSettings")),
                    E::new("历史版本",I::History,Action::Versions),
                ]);
                self.source_action(ui);
                self.tray_list(ui,11..=25);
            }
            2=>{
                self.tray_list(ui,26..=35);
                if self.has_system_images(){
                    use crate::edits::SystemImage as S;
                    self.action_cards(ui,&[
                        E::new("粘贴系统图片",I::ImagePlus,Action::System(S::Paste)),
                        E::new("复制到系统",I::Copy,Action::System(S::Copy)),
                        E::new("合并复制到系统",I::Layers,Action::System(S::Merged)),
                    ]);
                }
                self.tray_list(ui,36..=57);
                self.tray_list(ui,[116,303,304,305]);
            }
            3=>{
                use mousedraw_edits::geometry::Basis;
                self.tray_list(ui,58..=73);
                self.action_cards(ui,&[
                    E::new("旋转 180°",I::RotateCw,Action::Turn(Basis::Half)),
                    E::new("垂直翻转图像",I::FlipVertical2,Action::Turn(Basis::FlipY)),
                ]);
                self.tray_list(ui,74..=95);
                self.tray_list(ui,395..=400);
            }
            4=>{
                self.tray_list(ui,96..=170);
                self.tray_list(ui,406..=412);
            }
            5=>{
                self.tray_list(ui,[319,320,321,284,286,287]);
                ui.separator();
                self.tray_list(ui,348..=353);
                self.tray_list(ui,74..=95);
            }
            6=>self.tray_list(ui,209..=242),
            7=>{
                self.touch_links(ui);
                self.tray_list(ui,[313,314,315,316,317,354,401,322,323,324,325,22,23,24,25]);
                self.tray_list(ui,373..=379);
            }
            _=>{
                self.action_cards(ui,&[
                    E::new("参考图",I::ImagePlus,Action::Reference),E::cmd("新建工程",I::File,1),
                    E::cmd("置入图像",I::ImagePlus,3),E::cmd("保存工程",I::Save,6),
                    E::cmd("工程另存为",I::Copy,7),E::cmd("保存副本到设备",I::Copy,8),
                ]);
                ui.separator();
                self.action_cards(ui,&[
                    E::cmd("导出作品",I::Download,9),E::new("批量导出",I::Images,Action::Export("batchExport")),
                    E::new("导出首选项",I::Settings2,Action::Export("exportSettings")),E::cmd("切片与导出",I::Grid,66),
                ]);
                self.source_action(ui);
                ui.separator();
                self.action_cards(ui,&[
                    E::new("历史版本",I::History,Action::Versions),E::cmd("PSD 往返编辑",I::ArrowLeftRight,10),
                    E::cmd("画布大小",I::Crop,61),E::cmd("裁剪与拉直",I::Crop,62),
                    E::cmd("图层复合",I::Layers,406),E::cmd("新建矢量图层",I::PenTool,292),
                    E::cmd("矢量线设置…",I::PenTool,295),E::cmd("钢笔",I::PenTool,288),
                    E::cmd("混色…",I::Palette,379),E::cmd("仿制源…",I::Copy,296),
                    E::cmd("历史与快照",I::History,317),E::cmd("动作面板",I::Images,401),
                    E::cmd("色彩管理与校样…",I::Palette,397),E::cmd("批处理…",I::Layers,405),
                    E::cmd("管理画板",I::Crop,169),E::cmd("通道与直方图",I::Layers,354),
                    E::cmd("路径…",I::PenTool,413),E::cmd("尺规与透视…",I::Grid,230),
                    E::cmd("标尺与参考线",I::Ruler,225),E::cmd("来自图层的图框",I::Layers,170),
                    E::cmd("矢量钢笔",I::PenTool,285),E::new("素材库",I::LibraryBig,Action::Materials),
                    E::cmd("局域网同步",I::FolderSync,22),E::cmd("新建图层",I::Layers,110),
                    E::cmd("清除图层",I::BrushCleaning,116),E::cmd("工作台设置",I::Settings2,23),
                    E::cmd("关闭工程",I::X,12),E::new("搜索命令",I::Search,Action::Shortcuts),
                ]);
                ui.separator();
                self.touch_links(ui);
            }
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
            E::new("画布视图",I::Maximize,Action::Page(Page::View)),E::new("素材库",I::LibraryBig,Action::Materials),
            E::cmd("NovelAI",I::Sparkles,318),E::cmd("精修框",I::ScanLine,347),
            E::new("界面布局",I::Tablet,Action::Layout),E::new("参考图",I::Image,Action::Reference),
            E::cmd("笔刷设置",I::Settings2,313),E::cmd("工作台设置",I::Settings,23),
        ],4,false);
        if self.shell.active_layout!=Mode::Sketch{
            ui.horizontal_wrapped(|ui|{
                ui.spacing_mut().interact_size.y=34.;
                if ui.button(if self.slider_right(){"工具条移到左侧"}else{"工具条移到右侧"}).clicked(){self.tray_run(Action::TraySide);}
                if ui.button(if self.shell.options.footer{"隐藏底栏"}else{"显示底栏"}).clicked(){self.tray_run(Action::ToggleFooter);}
            });
        }
        if matches!(self.shell.active_layout,Mode::Tablet|Mode::Sketch){
            self.action_cards(ui,&[E::new("创作浮条",I::DraftingCompass,Action::Creative)]);
        }
        ui.collapsing("快捷操作栏",|ui|self.shortcut_bar(ui,true));
    }
    fn tray_list(&mut self,ui:&mut Ui,codes:impl IntoIterator<Item=u16>){
        let entries=codes.into_iter().filter(|&id|self.supports_command(id)).map(|id|
            E::cmd(self.shortcuts.title(id),self.pad_icon(id),id)
        ).collect::<Vec<_>>();
        self.action_cards(ui,&entries);
    }
    // Share row height across both columns. A wrapped command remains
    // completely readable and takes the whole touch target in either column.
    fn action_cards(&mut self,ui:&mut Ui,commands:&[Entry]){
        let c=color(ui);
        let cols=if ui.available_width()<225.{1}else{2};
        let w=(ui.available_width()-5.*(cols-1) as f32)/cols as f32;
        for row in commands.chunks(cols){
            let labels=row.iter().map(|item|ui.painter().layout(item.title.to_owned(),
                egui::FontId::proportional(13.),c.text,(w-if item.children.is_some(){60.}else{41.}).max(28.))).collect::<Vec<_>>();
            let height=labels.iter().fold(41f32,|h,a|h.max(18.+a.size().y));
            let (row_id,space)=ui.allocate_space(vec2(ui.available_width(),height));
            for (i,(item,text)) in row.iter().zip(labels).enumerate(){
                let r=cell(space.left()+i as f32*(w+5.),space.top(),w,height);
                let id=if let Action::Command(code)=item.action {
                    Id::new(("pad-action",code))
                } else { row_id.with(i) };
                let resp=ui.interact(r,id,Sense::click());
                let on=item.enabled(self);
                let active=if let Some((key,_))=self.shell.tray.submenu {
                    matches!(item.action,Action::Command(id) if id==key)
                }else{item.active(self)};
                if on&&(active||resp.hovered()){ui.painter().rect_filled(r,6.,if active{c.pink}else{c.hover});}
                let ink=if !on{c.grip}else if active{c.accent}else{c.text};
                let at=if let Action::Command(code)=item.action{
                    self.pad_glyph(ui,r,code,item.icon,ink)
                }else{
                    glyph(ui,cell(r.left()+8.,r.top(),17.,height),item.icon,17.,ink);
                    r.left()+35.
                };
                if item.children.is_some(){
                    glyph(ui,cell(r.right()-21.,r.top(),14.,height),Icon::ChevronRight,14.,ink);
                }
                let at=pos2(at,r.center().y-text.size().y/2.);
                ui.painter().galley_with_override_text_color(at,text,ink);
                if on&&resp.clicked(){
                    if let (Action::Command(code),Some(codes))=(item.action,item.children){
                        self.shell.tray.submenu=(!self.shell.tray.submenu.is_some_and(|s|s.0==code))
                            .then_some((code,codes));
                        ui.ctx().request_repaint();
                    }else{self.tray_run(item.action);}
                }
                if let Action::Command(id)=item.action&&resp.hovered(){
                    let key=self.shortcuts.label(id);
                    if !key.is_empty(){resp.on_hover_text(key);}
                }
            }
        }
    }
}
