use super::*;
use egui::{Align,ComboBox,DragValue,Layout,ScrollArea};
mod frame_ui;
mod regions;
fn enabled(ui:&mut Ui,label:&str,allowed:bool)->bool{
    ui.add_enabled(allowed,egui::Button::new(label)).clicked()
}
fn title(ui:&mut Ui,label:&str){
    ui.add_space(5.);ui.strong(label);ui.add_space(3.);
}
impl Panel{
    pub(super) fn show(&mut self,d:&mut Desk,ctx:&Context){
        self.keys(ctx);
        let screen=ctx.screen_rect().size().max(vec2(216.,176.));
        let touch=d.android||screen.x<780.;
        let narrow=screen.x<664.||screen.y>screen.x*1.26;
        let modal=egui::Modal::new("region-editor".into()).frame(egui::Frame::NONE).show(ctx,|ui|{
            let c=color(ui);
            let (outer,_)=ui.allocate_exact_size(screen,Sense::hover());
            ui.painter().rect_filled(outer,0.,c.sheet);
            let header=Rect::from_min_size(outer.min,vec2(screen.x,if touch{54.}else{47.}));
            let footer=Rect::from_min_max(outer.left_bottom()-vec2(0.,if touch{42.}else{36.}),outer.max);
            let content=Rect::from_min_max(header.left_bottom(),footer.right_top());
            let mut canvas=content;let mut panel=content;
            if self.inspector{
                if narrow{
                    panel.min.y=panel.bottom()-(content.height()*0.44).clamp(60.,420.);
                    canvas.max.y=panel.top()-1.;
                }else{
                    let w=(screen.x*0.265).clamp(298.,370.);
                    if self.left{panel.max.x=panel.left()+w;canvas.min.x=panel.right()+1.;}
                    else{panel.min.x=panel.right()-w;canvas.max.x=panel.left()-1.;}
                }
                let mut controls=section(ui,"region-options",panel.shrink2(vec2(12.,8.)));
                if self.drag.is_none()&&self.control.is_none()&&ctx.input(|i|!i.events.is_empty())&&
                    (ctx.wants_keyboard_input()||ctx.memory(|m|m.any_popup_open())||ctx.input(|i|i.pointer.interact_pos().is_some_and(|q|panel.contains(q)))){
                    self.control=Some(self.draft.clone());
                }
                let ready=self.delivery.is_none()&&!self.awaiting&&self.drag.is_none();
                controls.add_enabled_ui(ready,|ui|self.inspector(d,ui,touch));
                if !ctx.input(|i|i.pointer.any_down())&&!ctx.wants_keyboard_input(){self.finish_control();}
            }
            self.header(&mut section(ui,"region-tools",header.shrink2(vec2(9.,0.))),touch);
            self.board(d,ui,canvas,touch);
            self.footer(&mut section(ui,"region-bottom",footer.shrink2(vec2(8.,0.))),touch);
            for y in [header.bottom(),footer.top()]{ui.painter().hline(outer.x_range(),y,Stroke::new(1.,c.edge));}
        });
        if modal.should_close(){self.dismiss=true;}
        if self.drag.is_some()||self.pinch.is_some(){self.apply=false;}
    }
    fn keys(&mut self,ctx:&Context){
        if self.drag.is_some()||self.delivery.is_some()||self.awaiting||ctx.wants_keyboard_input()||ctx.memory(|m|m.any_popup_open()){return;}
        let key=|k|ctx.input(|i|i.key_pressed(k));
        let m=ctx.input(|i|i.modifiers);
        if key(Key::Enter){self.apply=true;}
        if key(Key::Num0)&&m.command{self.zoom_fit=true;}
        if key(Key::Z)&&m.command{self.undo(m.shift);}
        if key(Key::Y)&&m.command{self.undo(true);}
        if self.draft.book.locked{return;}
        if key(Key::A)&&m.command&&self.draft.spec.is_none(){self.draft.all();}
        let dx=i32::from(key(Key::ArrowRight))-i32::from(key(Key::ArrowLeft));
        let dy=i32::from(key(Key::ArrowDown))-i32::from(key(Key::ArrowUp));
        if (dx,dy)!=(0,0)||key(Key::Delete)||key(Key::Backspace)||m.command&&key(Key::J){
            let old=self.draft.clone();
            if key(Key::Delete)||key(Key::Backspace){self.draft.remove();}
            else if m.command&&key(Key::J){if let Err(e)=self.draft.duplicate(self.size){self.message=e;}}
            else{
                let shift=[dx,dy].map(|x|x*if m.shift{10}else{1});
                if self.tool==LayoutTool::Content&&let Some(spec)=&mut self.draft.spec{
                    spec.offset=tx::add(spec.offset,shift.map(f64::from));
                }else{self.draft.move_by(shift,self.size);}
            }
            self.remember(old);
        }
    }
    fn header(&mut self,ui:&mut Ui,touch:bool){
        let w=ui.available_width();
        let side=if touch{40.}else{31.};
        ui.spacing_mut().item_spacing.x=5.;
        ui.horizontal_centered(|ui|{
            if w>525.{ui.add_space(7.);ui.heading(&self.title);sep(ui,22.);}
            let width=(ui.available_width()-3.*side-24.).max(60.);
            let free=self.delivery.is_none()&&!self.awaiting;
            ScrollArea::horizontal().max_width(width).id_salt("region-actions")
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show(ui,|ui|{
                    ui.horizontal_centered(|ui|{
                        ui.add_enabled_ui(free&&!self.history.is_empty(),|ui|if icon(ui,Icon::Undo2,"撤销调整",false,side).clicked(){self.undo(false);});
                        ui.add_enabled_ui(free&&!self.redo.is_empty(),|ui|if icon(ui,Icon::Redo2,"重做调整",false,side).clicked(){self.undo(true);});
                        sep(ui,21.);
                        let frame=self.draft.spec.is_some();
                        for (tool,symbol,name) in [(LayoutTool::Select,Icon::Move,if frame{"图框"}else{"选择"}),
                            (if frame{LayoutTool::Content}else{LayoutTool::Draw},Icon::Scan,if frame{"内容"}else{"绘制"}),
                            (LayoutTool::Hand,Icon::Hand,"平移预览")]{
                            if icon(ui,symbol,name,self.tool==tool,side).clicked(){
                                self.tool=tool;if frame&&tool!=LayoutTool::Hand{self.tab=usize::from(tool==LayoutTool::Content);}
                            }
                        }
                        if icon(ui,Icon::Magnet,"边缘吸附　按住 Ctrl 暂停",self.snap,side).clicked(){self.snap=!self.snap;}
                        if !touch&&icon(ui,Icon::PanelLeft,"交换面板位置",self.left,side).clicked(){self.left=!self.left;}
                        if let Some(v)=self.draft.current()&&w>=920.{
                            sep(ui,22.);ui.label(format!("{} × {} px",v.area[2],v.area[3]));
                        }
                    });
                });
            ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
                let accept=if self.draft.spec.is_some(){"应用图框"}else if self.draft.book.kind==Kind::Slices{"保存切片"}else{"应用画板"};
                ui.add_enabled_ui(free&&self.drag.is_none(),|ui|{
                    if icon(ui,Icon::Check,accept,true,side).clicked(){self.apply=true;}
                });
                if icon(ui,Icon::X,"取消   Esc",false,side).clicked(){
                    if let Some(job)=&mut self.delivery{job.cancel();}else{self.dismiss=true;}
                }
                if icon(ui,Icon::Settings2,"显示设置",self.inspector,side).clicked(){self.inspector=!self.inspector;}
            });
        });
    }
    fn inspector(&mut self,d:&mut Desk,ui:&mut Ui,touch:bool){
        let frame=self.draft.spec.is_some();let slices=self.draft.book.kind==Kind::Slices;
        let labels:&[&str]=if frame{&["图框","内容"]}else if slices{&["切片","分割与排列","导出"]}else{&["画板","图层","分区","导出"]};
        ui.spacing_mut().interact_size.y=if touch{38.}else{30.};
        ui.horizontal_wrapped(|ui|{
            for (i,name) in labels.iter().enumerate(){
                if ui.selectable_value(&mut self.tab,i,*name).clicked()&&frame{
                    self.tool=if i==0{LayoutTool::Select}else{LayoutTool::Content};
                }
            }
        });
        ui.separator();
        ScrollArea::vertical().id_salt(("region-pages",self.tab)).auto_shrink([false,false]).show(ui,|ui|{
            if !self.message.is_empty(){ui.colored_label(color(ui).accent,&self.message);ui.separator();}
            if frame{self.frame_ui(d,ui);}
            else if self.tab==labels.len()-1{self.output_options(d,ui);}
            else if self.tab==0{self.area_options(ui);}
            else if !slices&&self.tab==1{self.layers(ui);}
            else{self.arrangement(ui);}
        });
    }
    fn footer(&mut self,ui:&mut Ui,touch:bool){
        let side=if touch{36.}else{28.};
        ui.horizontal_centered(|ui|{
            if let Some(job)=&mut self.delivery{
                ui.spinner();ui.label(job.status());
                if ui.button("取消导出").clicked(){job.cancel();}
                return;
            }
            let center=self.view.rect.center();
            if icon(ui,Icon::Minus,"缩小",false,side).clicked(){self.view.gesture(center,center,0.8,0.);}
            if ui.button(format!("{:.1}%",self.view.zoom*100.)).on_hover_text("实际像素").clicked(){
                self.view.gesture(center,center,1./(self.view.zoom*ui.ctx().pixels_per_point()),0.);
            }
            if icon(ui,Icon::Plus,"放大",false,side).clicked(){self.view.gesture(center,center,1.25,0.);}
            if icon(ui,Icon::Maximize,"适应窗口",false,side).clicked(){self.zoom_fit=true;}
            if ui.available_width()>200.&&self.draft.spec.is_none(){
                let count=self.draft.selected.len();
                ui.label(format!("已选 {count} / {}",self.draft.book.items.len()));
                if !self.auto.is_empty(){ui.small(format!("自动 {}",self.auto.len()));}
            }
            if ui.available_width()>265.{
                let note=if !self.message.is_empty(){self.message.as_str()}else if self.draft.book.locked{"切片已锁定"}
                    else{match self.tool{
                        LayoutTool::Draw=>"拖出新区域   Shift 正方形   Alt 从中心绘制",LayoutTool::Content=>"拖动内容调整取景",
                        LayoutTool::Select if self.draft.spec.is_none()=>"拖动边框或控制点   Shift 多选   方向键微调",
                        LayoutTool::Select=>"拖动调整图框位置与尺寸",LayoutTool::Hand=>"拖动平移，双指缩放或旋转",
                    }};
                ui.with_layout(Layout::right_to_left(Align::Center),|ui|{ui.add(egui::Label::new(note).truncate());});
            }
        });
    }
    fn dimensions(&mut self,ui:&mut Ui){
        let ready=self.draft.free();
        let Some(item)=self.draft.current_mut()else{return;};
        ui.text_edit_singleline(&mut item.name);
        title(ui,"位置与尺寸");
        ui.add_enabled_ui(ready,|ui|{
            for (k,pair) in [["X","Y"],["宽","高"]].into_iter().enumerate(){
                ui.horizontal_wrapped(|ui|{
                    for (i,label) in pair.into_iter().enumerate(){
                        ui.label(label);
                        let range=if k==0{0..=self.size[i]as i32-item.area[i+2]}else{1..=self.size[i]as i32};
                        ui.add(DragValue::new(&mut item.area[2*k+i]).range(range).suffix(" px"));
                    }
                });
            }
            item.area=data::limit(item.area,self.size);
        });
    }
}
