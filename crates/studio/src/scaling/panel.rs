use super::*;
use lucide_icons::Icon;
use egui::{RichText,Stroke};
use crate::dock::chrome::section;

fn icon(ui:&mut Ui,symbol:Icon,title:&str,selected:bool)->bool{
    let side=if ui.ctx().screen_rect().width()<670.{33.}else{29.};
    widgets::icon(ui,symbol,title,selected,side).clicked()
}
fn enabled(ui:&mut Ui,symbol:Icon,title:&str,active:bool)->bool{
    ui.add_enabled_ui(active,|ui|icon(ui,symbol,title,false)).inner
}
fn heading(ui:&mut Ui,label:&str){ui.add_space(4.);ui.strong(label);}
impl Session{
    fn top(&mut self,ui:&mut Ui,now:f64,narrow:bool)->bool{
        let c=widgets::color(ui);
        ui.horizontal_centered(|ui|{
            let title=ui.strong("内容识别缩放");
            #[cfg(test)] {self.bounds[1]=title.rect;}
            let _=title;
            if !narrow{ui.weak("Content-Aware Scale");}
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                let close=widgets::icon(ui,Icon::X,"取消",false,33.);
                #[cfg(test)] {self.bounds[2]=close.rect;}
                if icon(ui,Icon::RotateCcw,"重置缩放参数",false){
                    let old=std::mem::replace(&mut self.q,self.setup.start());
                    self.push(old,now);self.zoom=1.;self.pan=Vec2::ZERO;
                }
                if enabled(ui,Icon::Redo2,"重做缩放调整",!self.redo.is_empty()){self.swap(true,now);}
                if enabled(ui,Icon::Undo2,"撤销缩放调整",!self.undo.is_empty()){self.swap(false,now);}
                if !narrow{
                    ui.colored_label(c.sub,format!("{} × {} px",self.setup.size[0],self.setup.size[1]));
                }
                close.clicked()
            }).inner
        }).inner
    }
    fn toolbar(&mut self,ui:&mut Ui,narrow:bool){
        ui.horizontal_centered(|ui|{
            for (tool,label) in [(Tool::Resize,"缩放"),(Tool::Brush(Pen::Protect),"保护"),(Tool::Brush(Pen::Reduce),"优先调整"),(Tool::Brush(Pen::Erase),"擦除")]{
                if ui.selectable_label(self.tool==tool,label).clicked(){
                    self.tool=tool;self.compare=false;
                    self.tab=if tool==Tool::Resize{Tab::Size}else{Tab::Protect};
                }
            }
            if icon(ui,Icon::Hand,"抓手 · 空格拖动",self.tool==Tool::Pan){self.tool=Tool::Pan;}
            if icon(ui,Icon::Grid2X2,"三分网格",self.grid){self.grid=!self.grid;}
            if !narrow{
                ui.separator();
                ui.weak(if matches!(self.tool,Tool::Brush(_)){"在原始图层上涂画保护区域"}else{"拖动锚点缩放，拖动画面移动"});
            }
        });
    }
    fn navigation(&mut self,ui:&mut Ui,narrow:bool){
        ui.horizontal_centered(|ui|{
            if icon(ui,Icon::Minus,"缩小预览",false){self.magnify(0.8,self.screen.center());}
            let ratio=self.paper.width()/self.setup.size[0]as f32*100.;
            ui.label(format!("{ratio:.1}%"));
            if icon(ui,Icon::Plus,"放大预览",false){self.magnify(1.25,self.screen.center());}
            if icon(ui,Icon::Maximize,"适合窗口",false){self.pan=Vec2::ZERO;self.zoom=1.;}
            if icon(ui,Icon::Scan,"聚焦缩放源区域",self.focus){self.focus=!self.focus;self.zoom=1.;self.pan=Vec2::ZERO;}
            if icon(ui,if self.compare{Icon::EyeOff}else{Icon::Eye},"对比缩放原图",self.compare){self.compare=!self.compare;}
            if !narrow{
                let t=self.q.target;
                ui.weak(format!("  {:.1} × {:.1} px",t.w,t.h));
            }
        });
    }
    fn anchor(&mut self,ui:&mut Ui){
        let c=widgets::color(ui);
        let side=if ui.ctx().screen_rect().width()<620.{24.}else{21.};
        let width=side*3.;
        let (frame,_)=ui.allocate_exact_size(Vec2::splat(width),egui::Sense::hover());
        ui.painter().rect_stroke(frame.shrink(side*0.5),0.,Stroke::new(1.,c.grip),egui::StrokeKind::Inside);
        for n in 0..9u8{
            let a=frame.min+vec2((n%3)as f32*side,(n/3)as f32*side);
            let r=Rect::from_min_size(a,Vec2::splat(side));
            let hit=ui.interact(r,ui.id().with(("scale-origin",n)),egui::Sense::click());
            if hit.clicked(){self.q.anchor=n;}
            let color=if n==self.q.anchor{c.accent}else if hit.hovered(){c.text}else{c.grip};
            ui.painter().circle_filled(r.center(),if n==self.q.anchor{5.}else{3.8},color);
        }
    }
    fn size_controls(&mut self,ui:&mut Ui){
        ui.horizontal_wrapped(|ui|{
            ui.label("缩放范围");
            egui::ComboBox::from_id_salt("scale-scope").selected_text(match self.q.scope{
                Scope::Canvas=>"画布范围",Scope::Contents=>"图层内容",Scope::Selection=>"当前选区"
            }).show_ui(ui,|ui|{
                for (scope,label) in [(Scope::Contents,"图层内容"),(Scope::Canvas,"画布范围"),(Scope::Selection,"当前选区")]{
                    if scope==Scope::Selection&&self.setup.selection.is_none(){continue;}
                    if ui.selectable_label(self.q.scope==scope,label).clicked()&&scope!=self.q.scope{
                        if let Err(e)=self.q.use_scope(&self.setup,scope){self.error=e;}
                        self.pan=Vec2::ZERO;self.zoom=1.;
                    }
                }
            });
        });
        heading(ui,"参考点");
        ui.horizontal(|ui|{
            self.anchor(ui);
            ui.add_space(6.);
            ui.vertical(|ui|{
                for (index,axis) in ["X","Y"].into_iter().enumerate(){
                    let base=self.q.coordinate()[index];
                    let mut coordinate=base;
                    ui.horizontal(|ui|{
                        ui.label(axis);
                        if ui.add(egui::DragValue::new(&mut coordinate).speed(0.5).range(-65536.0..=98304.).suffix(" px").max_decimals(3)).changed(){
                            let dx=coordinate-base;
                            if index==0{self.q.shift(dx,0.);}else{self.q.shift(0.,dx);}
                        }
                    });
                }
            });
        });
        ui.checkbox(&mut self.q.relative,"相对位置");
        ui.separator();
        ui.horizontal_wrapped(|ui|{
            ui.selectable_value(&mut self.percent,true,"百分比");
            ui.selectable_value(&mut self.percent,false,"像素");
            if icon(ui,if self.q.linked{Icon::Link2}else{Icon::Unlink2},"锁定宽高比",self.q.linked){self.q.linked=!self.q.linked;}
        });
        for (vertical,label) in [(false,"宽"),(true,"高")]{
            let t=self.q.target;let s=self.q.source;
            let unit=if vertical{s.h}else{s.w};
            let mut value=if vertical{t.h}else{t.w};
            let mut range=1.0..=seams::SIDE_LIMIT;
            if self.percent{value*=100./unit;range=100./unit..=100.*seams::SIDE_LIMIT/unit;}
            ui.horizontal(|ui|{
                ui.label(label);
                if ui.add(egui::DragValue::new(&mut value).speed(0.4).max_decimals(3).range(range).suffix(if self.percent{" %"}else{" px"})).changed(){
                    self.q.dimension(vertical,value,self.percent);
                }
                ui.weak(format!("原始 {unit:.0} px"));
            });
        }
        ui.horizontal_wrapped(|ui|{ui.checkbox(&mut self.centered,"从中心拖动");ui.checkbox(&mut self.snap,"对齐像素");});
        let mut amount=self.q.amount*100.;
        if ui.add(egui::Slider::new(&mut amount,0.0..=100.).suffix("%").text("识别量")).changed(){self.q.amount=amount/100.;}
        ui.weak("识别量为 0 时使用均匀缩放。按 Shift 锁定比例，按 Alt 围绕中心缩放。");
    }
    fn protect_controls(&mut self,ui:&mut Ui){
        let guard=&mut self.q.guard;
        heading(ui,"保护来源");
        let title=self.setup.choices.iter().find(|(s,_)|*s==guard.source).map_or("无",|(_,name)|name.as_str());
        egui::ComboBox::from_id_salt("scale-protect").width(ui.available_width().min(247.)).selected_text(title).show_ui(ui,|ui|{
            for (choice,name) in &self.setup.choices{ui.selectable_value(&mut guard.source,*choice,name);}
        });
        ui.horizontal_wrapped(|ui|{
            ui.add_enabled(guard.source!=Guard::None,egui::Checkbox::new(&mut guard.inverted,"反相保护"));
            if !self.setup.mask{ui.checkbox(&mut guard.skin,"保护肤色").on_hover_text("仅按局部暖色区域计算保护权重");}
        });
        ui.separator();
        heading(ui,"保护笔");
        ui.horizontal_wrapped(|ui|{
            for (pen,name) in [(Pen::Protect,"保护"),(Pen::Reduce,"优先调整"),(Pen::Erase,"擦除")]{
                if ui.selectable_value(&mut self.tool,Tool::Brush(pen),name).changed(){self.compare=false;}
            }
        });
        ui.add(egui::Slider::new(&mut self.size,1.0..=4096.).logarithmic(true).suffix(" px").text("大小"));
        for (label,value,min) in [("强度",&mut self.opacity,1.),("叠加显示",&mut self.overlay,5.)]{
            let mut percent=*value*100.;
            if ui.add(egui::Slider::new(&mut percent,min..=100.).suffix("%").text(label)).changed(){*value=percent*0.01;}
        }
        ui.checkbox(&mut self.pressure,"压感控制大小");
        if ui.add_enabled(!guard.marks.is_empty(),egui::Button::new("清除手绘标记")).clicked(){guard.marks.clear();}
        ui.weak("红色区域优先保留比例，蓝色区域优先压缩或拉伸。擦除只影响手绘标记。");
        if !guard.active(){self.q.save_channel=false;}
    }
    fn output_controls(&mut self,ui:&mut Ui){
        heading(ui,"分析精度");
        ui.horizontal_wrapped(|ui|{
            for (q,label) in [(Quality::Quick,"快速"),(Quality::Normal,"标准"),(Quality::Fine,"精细")]{ui.selectable_value(&mut self.q.quality,q,label);}
        });
        heading(ui,"插值");
        egui::ComboBox::from_id_salt("scale-sampler").selected_text(self.q.kernel.name()).show_ui(ui,|ui|{
            for kernel in [Kernel::Nearest,Kernel::Linear,Kernel::Cubic,Kernel::Lanczos]{ui.selectable_value(&mut self.q.kernel,kernel,kernel.name());}
        });
        ui.separator();
        if self.setup.linked{
            ui.add_enabled(self.q.scope!=Scope::Selection,egui::Checkbox::new(&mut self.q.linked_masks,"移动链接蒙版"));
            if self.q.scope==Scope::Selection{ui.weak("局部选区变形时保持链接蒙版的位置");}
        }
        if !self.setup.mask{
            ui.add_enabled(self.q.guard.active(),egui::Checkbox::new(&mut self.q.save_channel,"保存保护区域为通道"));
            ui.add_enabled(!self.setup.copy_required,egui::Checkbox::new(&mut self.q.copy,"新建缩放副本"));
            if self.setup.copy_required{ui.weak("保留可编辑原稿，缩放结果写入像素副本。");}
        }
        ui.weak("预览使用较小的分析图，确定后从原图采样。启用副本时会隐藏原图层。");
    }
    fn controls(&mut self,ui:&mut Ui,now:f64){
        let previous=self.q.clone();
        ui.horizontal_wrapped(|ui|{
            for (tab,name) in [(Tab::Size,"尺寸"),(Tab::Protect,"保护"),(Tab::Output,"输出")]{
                if ui.selectable_value(&mut self.tab,tab,name).changed(){
                    self.tool=if tab==Tab::Protect{Tool::Brush(Pen::Protect)}else{Tool::Resize};
                    self.compare=false;
                }
            }
        });
        ui.separator();
        ui.spacing_mut().slider_width=(ui.available_width()-125.).clamp(62.,148.);
        match self.tab{
            Tab::Size=>self.size_controls(ui),
            Tab::Protect=>self.protect_controls(ui),
            Tab::Output=>self.output_controls(ui),
        }
        if self.q!=previous{
            if self.before.is_none(){self.before=Some(previous);}
            self.changed(now);
        }
        if !ui.input(|i|i.pointer.any_down())&&let Some(old)=self.before.take(){self.push(old,now);}
    }

    // A modal can offer a very large available height while it is measuring.
    // Reserve the frame once. Children are clipped to their own rectangles and
    // never enlarge the parent by requesting all of the remaining space.
    fn frame(&mut self,ui:&mut Ui,d:&Desk,size:Vec2)->Option<bool>{
        let c=widgets::color(ui);
        let r=ui.allocate_exact_size(size,egui::Sense::hover()).0;
        let portrait=r.height()>466.&&(r.width()<711.||r.width()<r.height()*0.92);
        let compact=portrait||r.width()<788.;
        let short=r.height()<378.;
        let header=Rect::from_min_size(r.min,vec2(r.width(),if short{36.}else{42.}));
        let footer=Rect::from_min_max(pos2(r.left(),r.bottom()-if short{41.}else{49.}),r.max);
        let inside=r.shrink2(vec2(9.,0.));
        ui.painter().hline(r.x_range(),header.bottom(),Stroke::new(1.,c.edge));
        ui.painter().hline(r.x_range(),footer.top(),Stroke::new(1.,c.edge));
        let mut top=section(ui,"scale-heading",header.shrink2(vec2(9.,1.)));
        top.spacing_mut().item_spacing.x=if r.width()<366.{1.}else{4.};
        let mut close=self.top(&mut top,d.now,compact);
        let strip=Rect::from_min_max(pos2(inside.left(),header.bottom()+2.),pos2(inside.right(),header.bottom()+40.));
        let mut tools=section(ui,"scale-tools",strip);
        tools.spacing_mut().item_spacing.x=3.;
        egui::ScrollArea::horizontal().id_salt("scale-tool-scroll").show(&mut tools,|ui|self.toolbar(ui,compact));
        let mut board=Rect::from_min_max(pos2(inside.left(),strip.bottom()+2.),pos2(inside.right(),footer.top()-5.));
        let mut inspector=board;
        if portrait{
            let h=(board.height()*0.42).clamp(132.,430.);
            inspector.min.y=board.bottom()-h;
            board.max.y=inspector.top()-8.;
            ui.painter().hline(inspector.x_range(),inspector.top()-4.,Stroke::new(1.,c.edge));
        }else{
            let width=if compact{(board.width()*0.41).clamp(154.,280.)}else{(board.width()*0.31).clamp(268.,332.)};
            inspector.min.x=board.right()-width;
            board.max.x=inspector.left()-18.;
            ui.painter().vline(inspector.left()-9.,inspector.y_range(),Stroke::new(1.,c.edge));
        }
        let mut viewport=board;
        viewport.max.y-=if short{34.}else{39.};
        let navigation=Rect::from_min_max(pos2(board.left(),viewport.bottom()+1.),board.max);
        let mut canvas=section(ui,"scale-viewport",viewport);
        self.canvas(&mut canvas,viewport.size(),d.now);
        let mut nav=section(ui,"scale-navigation",navigation);
        nav.spacing_mut().item_spacing.x=3.;
        egui::ScrollArea::horizontal().id_salt("scale-view-scroll").show(&mut nav,|ui|self.navigation(ui,board.width()<415.));
        let mut controls=section(ui,"scale-inspector",inspector);
        controls.spacing_mut().item_spacing=vec2(5.,5.);
        controls.spacing_mut().interact_size.y=if d.android||portrait{32.}else{27.};
        egui::ScrollArea::vertical().id_salt(("scale-inspector-scroll",self.tab as u8))
            .auto_shrink([false,false]).min_scrolled_height(12.).show(&mut controls,|ui|self.controls(ui,d.now));
        let issue=self.q.check(&self.setup).err();
        let status=issue.as_deref().unwrap_or(&self.error);
        let can=issue.is_none()&&(self.q.changed()||self.q.save_channel)&&self.drag.is_none();
        if !status.is_empty(){
            let warning=Rect::from_min_max(pos2(viewport.left()+3.,viewport.bottom()-30.),viewport.max-vec2(3.,3.));
            ui.painter().rect_filled(warning,4.,c.pink);
            let mut message=section(ui,"scale-warning",warning.shrink2(vec2(4.,0.)));
            message.horizontal_centered(|ui|{
                ui.add(egui::Label::new(RichText::new(status).color(c.accent)).truncate()).on_hover_text(status);
            });
        }
        let mut actions=section(ui,"scale-footer",footer.shrink2(vec2(9.,1.)));
        let (cancel,confirm)=actions.horizontal_centered(|ui|{
            ui.spacing_mut().item_spacing.x=6.;
            if !self.setup.mask&&footer.width()>305.{
                ui.add_enabled(!self.setup.copy_required,egui::Checkbox::new(&mut self.q.copy,"新建缩放副本"));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                let ok=egui::Button::new(RichText::new("确定").strong().color(c.accent)).fill(c.pink).min_size(vec2(78.,34.));
                let confirm=ui.add_enabled(can,ok);
                let cancel=ui.add_sized([70.,34.],egui::Button::new("取消"));
                (cancel,confirm)
            }).inner
        }).inner;
        #[cfg(test)] {
            self.bounds[0]=r;
            self.bounds[3]=strip;
            self.bounds[4]=viewport;
            self.bounds[5]=navigation;
            self.bounds[6]=inspector;
            self.bounds[7]=footer;
            self.bounds[8]=cancel.rect;
            self.bounds[9]=confirm.rect;
        }
        close|=cancel.clicked();
        if close{return Some(false);}
        let enter=can&&!ui.ctx().wants_keyboard_input()&&ui.input(|i|i.key_pressed(Key::Enter));
        (confirm.clicked()||enter).then_some(true)
    }
    pub(super) fn show(&mut self,d:&Desk,ctx:&Context)->Option<bool>{
        if self.final_job.is_some(){
            let dialog=egui::Modal::new("scale-progress".into()).show(ctx,|ui|{
                ui.set_width((ctx.screen_rect().width()-56.).clamp(185.,350.));
                ui.strong("正在进行内容识别缩放");
                ui.add(egui::ProgressBar::new(self.progress.load(Ordering::Relaxed)as f32/1000.).show_percentage());
                ui.button("取消计算").clicked()
            });
            return (dialog.inner||dialog.should_close()).then_some(false)
        }
        let screen=ctx.screen_rect().size();
        let max_height=if screen.y>screen.x*1.1{1150.}else{846.};
        let size=(screen-vec2(16.,16.)).min(vec2(1140.,max_height)).max(vec2(266.,250.));
        let chrome=crate::dock::chrome::Chrome::from_visuals(&ctx.style().visuals);
        let dialog=egui::Modal::new("content-scale".into())
            .frame(egui::Frame::new().fill(chrome.sheet).corner_radius(9.))
            .show(ctx,|ui|self.frame(ui,d,size));
        if dialog.should_close(){return Some(false);}
        if dialog.inner==Some(true)&&let Err(e)=self.apply(d){self.error=e;}
        dialog.inner
    }
}
