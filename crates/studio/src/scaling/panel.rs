use super::*;
use lucide_icons::Icon;
use egui::{RichText,Stroke};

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
        ui.horizontal(|ui|{
            ui.strong("内容识别缩放");
            if !narrow{ui.weak("Content-Aware Scale");}
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                let close=icon(ui,Icon::X,"取消",false);
                if icon(ui,Icon::RotateCcw,"重置缩放参数",false){
                    let old=std::mem::replace(&mut self.q,self.setup.start());
                    self.push(old,now);self.zoom=1.;self.pan=Vec2::ZERO;
                }
                if enabled(ui,Icon::Redo2,"重做缩放调整",!self.redo.is_empty()){self.swap(true,now);}
                if enabled(ui,Icon::Undo2,"撤销缩放调整",!self.undo.is_empty()){self.swap(false,now);}
                if !narrow{
                    ui.colored_label(c.sub,format!("{} × {} px",self.setup.size[0],self.setup.size[1]));
                }
                close
            }).inner
        }).inner
    }
    fn toolbar(&mut self,ui:&mut Ui,narrow:bool){
        ui.horizontal_wrapped(|ui|{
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
        ui.horizontal(|ui|{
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

    fn body(&mut self,ui:&mut Ui,now:f64,height:f32,narrow:bool){
        let width=ui.available_width();
        if narrow{
            let preview=(height*0.49).clamp(106.,330.);
            self.canvas(ui,vec2(width,preview),now);
            self.navigation(ui,true);
            let controls=(height-preview-45.).max(68.);
            egui::ScrollArea::vertical().id_salt("scale-phone-controls").max_height(controls).min_scrolled_height(controls)
                .auto_shrink([false,false]).show(ui,|ui|self.controls(ui,now));
        }else{
            let control_width=(width*0.31).clamp(248.,314.);
            let left=(width-control_width-16.).max(160.);
            ui.horizontal_top(|ui|{
                ui.allocate_ui(vec2(left,height),|ui|{
                    ui.vertical(|ui|{
                        self.canvas(ui,vec2(left,height-42.),now);
                        self.navigation(ui,false);
                    });
                });
                ui.separator();
                ui.allocate_ui(vec2(control_width,height),|ui|{
                    ui.vertical(|ui|{
                        egui::ScrollArea::vertical().id_salt("scale-controls").max_height(height).min_scrolled_height(height)
                            .auto_shrink([false,false]).show(ui,|ui|self.controls(ui,now));
                    });
                });
            });
        }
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
        let screen=ctx.screen_rect();
        let narrow=screen.width()<716.;
        let rect_height=(screen.height()-if narrow{223.}else{197.}).clamp(210.,667.);
        let dialog=egui::Modal::new("content-scale".into()).show(ctx,|ui|{
            ui.set_width((screen.width()-44.).clamp(248.,1120.));
            ui.spacing_mut().item_spacing=vec2(5.,5.);
            ui.spacing_mut().interact_size.y=if narrow{31.}else{27.};
            if self.top(ui,d.now,narrow){return Some(false);}
            ui.separator();
            self.toolbar(ui,narrow);
            if screen.height()<452.{
                egui::ScrollArea::vertical().max_height((screen.height()-185.).max(98.)).show(ui,|ui|self.body(ui,d.now,rect_height,narrow));
            }else{self.body(ui,d.now,rect_height,narrow);}
            ui.separator();
            let issue=self.q.check(&self.setup).err();
            let status=issue.as_deref().unwrap_or(&self.error);
            if !status.is_empty(){
                ui.add(egui::Label::new(RichText::new(status).color(widgets::color(ui).accent)).truncate()).on_hover_text(status);
            }
            let can=issue.is_none()&&(self.q.changed()||self.q.save_channel)&&self.drag.is_none();
            let mut control=None;
            ui.horizontal_wrapped(|ui|{
                if !self.setup.mask{
                    ui.add_enabled(!self.setup.copy_required,egui::Checkbox::new(&mut self.q.copy,"新建缩放副本"));
                }
                ui.add_space((ui.available_width()-165.).max(0.));
                if ui.add_sized([69.,32.],egui::Button::new("取消")).clicked(){control=Some(false);}
                let c=widgets::color(ui);
                let ok=egui::Button::new(RichText::new("确定").strong().color(c.accent)).fill(c.pink).min_size(vec2(72.,32.));
                if ui.add_enabled(can,ok).clicked(){control=Some(true);}
            });
            if can&&!ctx.wants_keyboard_input()&&ctx.input(|i|i.key_pressed(Key::Enter)){control=Some(true);}
            control
        });
        if dialog.should_close(){return Some(false);}
        if dialog.inner==Some(true)&&let Err(e)=self.apply(d){self.error=e;}
        dialog.inner
    }
}
