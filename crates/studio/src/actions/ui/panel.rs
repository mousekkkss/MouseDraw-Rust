use super::*;
use egui::{Align2,FontId,Sense,Stroke};
use super::parameters::Form;

fn button(ui:&mut Ui,icon:Icon,name:&str,enable:bool,side:f32)->bool{
    ui.add_enabled_ui(enable,|ui|widgets::icon(ui,icon,name,false,side).clicked()).inner
}
fn command(ui:&mut Ui,name:&str,enable:bool)->bool{
    if ui.add_enabled(enable,egui::Button::new(name).frame(false)).clicked(){ui.close_menu();true}else{false}
}
fn transport(ui:&mut Ui,shape:u8,enable:bool,on:bool,side:f32)->bool{
    let c=widgets::color(ui);
    let (rect,r)=ui.allocate_exact_size(vec2(side,side),Sense::click());
    let color=if !enable{c.sub.gamma_multiply(0.37)}else if shape==1||on{c.accent}else{c.text};
    if on||r.hovered()&&enable{ui.painter().rect_filled(rect,5.,if on{c.pink}else{c.hover});}
    let mid=rect.center();
    let h=(side*0.19).clamp(4.8,7.8);
    match shape{
        0=>{ui.painter().rect_filled(egui::Rect::from_center_size(mid,vec2(h*1.85,h*1.85)),1.3,color);}
        1=>{ui.painter().circle_filled(mid,h,color);}
        _=>{ui.painter().add(egui::Shape::convex_polygon(vec![mid+vec2(-h*0.68,-h),mid+vec2(h,0.),mid+vec2(-h*0.68,h)],color,Stroke::NONE));}
    }
    r.on_hover_text(["停止录制","录制到所选动作","播放当前动作"][shape as usize]).clicked()&&enable
}
impl Actions{
    pub(super) fn panel(&mut self,d:&mut Desk,ctx:&Context){
        let screen=ctx.screen_rect();
        let mobile=d.android||screen.width()<650.;
        let side=if mobile{37.}else{29.};
        let width=(screen.width()-40.).clamp(237.,if mobile{332.}else{314.});
        let mut open=true;
        let cap=(screen.height()-104.).clamp(206.,650.);
        let start=egui::pos2((screen.right()-width-if mobile{26.}else{296.}).max(10.),if mobile{65.}else{92.});
        egui::Window::new("动作").id("desk-actions".into()).open(&mut open)
            .default_pos(start).default_width(width).min_width(238.).max_width((screen.width()-28.).clamp(240.,495.))
            .default_height(cap.min(442.)).min_height(188.).max_height(cap).resizable(true)
            .show(ctx,|ui|{
                ui.spacing_mut().item_spacing=vec2(4.,4.);
                ui.spacing_mut().interact_size.y=side;
                if self.library.loading(){ui.spinner();return;}
                let enabled=!self.modal();
                ui.add_enabled_ui(enabled,|ui|{
                    let side=side.min((ui.available_width()-30.)/7.);
                    self.toolbar(d,ui,side);
                    if self.recording(){
                        ui.horizontal(|ui|{
                            let c=widgets::color(ui);
                            ui.colored_label(c.accent,"录制中");
                            ui.weak(if self.book.tools{"含工具笔迹"}else{"不含工具笔迹"});
                            ui.label(format!("{} 步",self.book.selected().map_or(0,|r|r.steps.len())));
                        });
                    }
                    if self.library.blocked{
                        ui.colored_label(widgets::color(ui).accent,"本地库只读，请另行导出");
                    }
                    if !self.error.is_empty(){
                        ui.horizontal_wrapped(|ui|{
                            notice(ui,&self.error);
                            if ui.small_button("关闭提示").clicked(){self.error.clear();}
                        });
                    }else if !self.notice.is_empty()&&!self.recording(){
                        ui.add(egui::Label::new(RichText::new(&self.notice).weak().size(11.)).truncate()).on_hover_text(&self.notice);
                    }
                    ui.separator();
                    let bottom=if self.book.buttons{side+18.}else{side*2.+35.};
                    let space=(ui.available_height()-bottom).clamp(80.,cap);
                    egui::ScrollArea::vertical().id_salt("action-steps").max_height(space).min_scrolled_height(space)
                        .auto_shrink([false,false]).show(ui,|ui|self.list(d,ui,side,mobile));
                    if !self.book.buttons{
                        ui.separator();
                        self.step_buttons(d,ui,side);
                    }
                    ui.separator();
                    self.foot(d,ui,side);
                });
            });
        self.open=open;
        if !ctx.input(|i|i.pointer.primary_down()){self.dragging=None;}
    }

    fn toolbar(&mut self,d:&mut Desk,ui:&mut Ui,side:f32){
        let recording=self.recording();
        ui.horizontal(|ui|{
            ui.add_enabled_ui(!recording,|ui|{
                let mut next=None;
                egui::ComboBox::from_id_salt("action-set").width((ui.available_width()-side*3.-24.).max(82.))
                    .selected_text(short(&self.book.current().name,15)).show_ui(ui,|ui|{
                        for (index,set) in self.book.sets.iter().enumerate(){
                            if ui.selectable_label(set.id==self.book.set,format!("{}   {}",set.name,set.items.len())).clicked(){next=Some(index);}
                        }
                    });
                if let Some(set)=next{self.select(d,set,0);}
                if widgets::icon(ui,if self.book.buttons{Icon::List}else{Icon::Grid2X2},"按钮模式",self.book.buttons,side).clicked(){
                    self.book.buttons=!self.book.buttons;self.dirty(d);
                }
                if button(ui,Icon::FolderPlus,"新建动作集",self.book.sets.len()<act::MAX_SETS,side){
                    self.dialog=Some(Dialog::Properties(Settings::new(self,true,false)));
                }
                ui.menu_button("···",|ui|{
                    ui.set_min_width(168.);
                    ui.spacing_mut().interact_size.y=26.;
                    egui::ScrollArea::vertical().max_height((ui.ctx().screen_rect().height()-135.).clamp(156.,580.)).show(ui,|ui|self.menu(d,ui));
                });
            });
        });
    }
    fn menu(&mut self,d:&mut Desk,ui:&mut Ui){
        let chosen=self.chosen().is_some();
        let selected=self.book.selected().is_some();
        if ui.checkbox(&mut self.book.buttons,"按钮模式").changed(){self.dirty(d);}
        if ui.checkbox(&mut self.book.tools,"允许工具录制").on_hover_text("记录无贴图的笔刷参数和笔迹，省略笔尖及纹理图像").changed(){self.dirty(d);}
        if self.book.tools{ui.checkbox(&mut self.relative,"按画布比例回放笔迹");}
        ui.menu_button("播放速度",|ui|{
            for (pace,name) in act::SPEEDS{
                if ui.selectable_value(&mut self.book.pace,pace,name).changed(){self.dirty(d);ui.close_menu();}
            }
        });
        ui.separator();
        for (label,single) in [("从选中步骤播放",false),("只播放选中步骤",true)]{
            if command(ui,label,chosen)&&let Err(reason)=self.play(d,self.step.unwrap_or(0),single){self.fail(d,reason);}
        }
        if command(ui,"在此插入暂停…",selected){self.dialog=Some(Dialog::Edit(Box::new(Form::pause())));}
        if command(ui,"复制选中步骤",chosen){self.copy_step(d);}
        ui.separator();
        if command(ui,"动作选项…",selected){self.dialog=Some(Dialog::Properties(Settings::edit(self,false)));}
        if command(ui,"复制动作",selected)&&let Some(recipe)=self.book.selected().map(Recipe::duplicate){
            match self.book.append(recipe){
                Ok(())=>{self.step=None;self.dirty(d);}
                Err(e)=>self.fail(d,e),
            }
        }
        let current=self.book.current().items.iter().position(|a|a.id==self.book.selected);
        if let Some(i)=current{
            for (name,j) in [("上移动作",i.saturating_sub(1)),("下移动作",(i+1).min(self.book.current().items.len()-1))]{
                if command(ui,name,j!=i){self.book.current_mut().items.swap(i,j);self.dirty(d);}
            }
        }
        if command(ui,"删除动作…",selected){self.dialog=Some(Dialog::Delete(false));}
        if command(ui,"重命名动作集…",true){self.dialog=Some(Dialog::Properties(Settings::edit(self,true)));}
        if command(ui,"删除动作集…",true){self.dialog=Some(Dialog::Delete(true));}
        ui.separator();
        for (name,picker) in [("载入动作集…",Picker::Import),("导出当前集…",Picker::Set),("导出全部动作…",Picker::Library),("导出当前集为 ATN…",Picker::Atn)]{
            if command(ui,name,true){self.pick(d,picker);}
        }
        if command(ui,"批处理…",self.book.count()>0){self.dialog=Some(Dialog::Batch);}
    }

    fn list(&mut self,d:&mut Desk,ui:&mut Ui,side:f32,mobile:bool){
        let c=widgets::color(ui);
        let recording=self.recording();
        let count=self.book.current().items.len();
        if count==0{
            ui.vertical_centered(|ui|{
                ui.add_space(18.);
                ui.weak("当前动作集为空");
                if ui.button("新建并录制动作").clicked(){self.dialog=Some(Dialog::Properties(Settings::new(self,false,true)));}
                if ui.button("载入动作集").clicked(){self.pick(d,Picker::Import);}
            });
        }
        let mut movement=None;
        for i in 0..count{
            let item=&self.book.current().items[i];
            let active=item.id==self.book.selected;
            let buttons=self.book.buttons;
            let h=if buttons||mobile{40.}else{33.};
            let (r,hit)=ui.allocate_exact_size(vec2(ui.available_width(),h),Sense::click());
            if !ui.is_rect_visible(r)&&!active{continue;}
            let fill=if active&&!buttons{c.pink}else if hit.hovered()&&!recording{c.hover}else{c.mist};
            ui.painter().rect_filled(r,4.,fill);
            let color=tag(&item.color,if active{c.accent}else{c.grip});
            ui.painter().rect_filled(egui::Rect::from_min_size(r.min,vec2(if buttons{5.}else{3.},r.height())),2.,color);
            let mut left=r.left()+10.;
            if !buttons{
                let at=egui::pos2(left+4.,r.center().y);
                let dir=if active&&!self.collapsed{vec2(0.,1.)}else{vec2(1.,0.)};
                let side=vec2(-dir.y,dir.x);
                ui.painter().add(egui::Shape::convex_polygon(vec![at+dir*3.,at-dir*2.5+side*4.,at-dir*2.5-side*4.],color,Stroke::NONE));
                left+=14.;
            }
            let text=if active&&!buttons{c.accent}else{c.text};
            let details=if item.key.is_empty()||r.width()<225.{format!("{} 步",item.steps.len())}else{item.key.clone()};
            let width=(r.right()-left-64.).max(64.);
            ui.painter().with_clip_rect(r.intersect(ui.clip_rect())).text(
                egui::pos2(left,r.center().y),Align2::LEFT_CENTER,short(&item.name,(width/13.) as usize),FontId::proportional(13.),text);
            ui.painter().text(r.right_center()-vec2(9.,0.),Align2::RIGHT_CENTER,details,FontId::proportional(10.5),c.sub);
            let hit=hit.on_hover_text(&item.name);
            if hit.clicked()&&!recording{
                if active&&!buttons{self.collapsed=!self.collapsed;}
                else{self.select(d,self.book.index(),i);}
                if buttons&&let Err(e)=self.play(d,0,false){self.fail(d,e);}
            }
            if crate::widgets::double(&hit)&&!recording&&!buttons{self.dialog=Some(Dialog::Properties(Settings::edit(self,false)));}
            if !active||buttons||self.collapsed{continue;}
            let steps=self.book.current().items[i].steps.len();
            if steps==0{ui.weak("点击录制或添加步骤");}
            for index in 0..steps{
                let selected=self.step==Some(index);
                let step=&self.book.current().items[i].steps[index];
                let available=step.available();
                let mut enabled=step.enabled;
                let mut ask=step.ask;
                let mut edit=false;
                let mut choose=false;
                let mut ask_changed=false;
                let mut enabled_changed=false;
                let mut drag=false;
                let row=ui.push_id(("action-row",i,index),|ui|{
                    let height=if mobile{43.}else{36.};
                    let rect=egui::Rect::from_min_size(ui.next_widget_position(),vec2(ui.available_width(),height));
                    if selected{
                        ui.painter().rect_filled(rect,3.,c.field);
                        ui.painter().rect_filled(egui::Rect::from_min_size(rect.min,vec2(2.,height)),0.,c.accent);
                    }
                    ui.horizontal(|ui|{
                        ui.add_space(4.);
                        enabled_changed=ui.add_enabled(!recording&&available,egui::Checkbox::without_text(&mut enabled)).on_hover_text("启用此步骤").changed();
                        let s=if mobile{side}else{side-3.};
                        ui.add_enabled_ui(!recording&&available&&step.op["kind"]!="stop",|ui|{
                            if widgets::icon(ui,Icon::SlidersHorizontal,"播放前确认并调整参数",ask,s).clicked(){ask=!ask;ask_changed=true;}
                        });
                        let width=(ui.available_width()-s-6.).max(60.);
                        let (area,row)=ui.allocate_exact_size(vec2(width,height),Sense::click());
                        if ui.is_rect_visible(area){
                            let paint=ui.painter().with_clip_rect(area.intersect(ui.clip_rect()));
                            let caption=if available{parameters::summary(&step.op)}else{"不兼容 · 已停用".into()};
                            let label=if !enabled{c.sub}else if selected{c.accent}else{c.text};
                            let n=(width/12.) as usize;
                            paint.text(area.left_center()-vec2(0.,if caption.is_empty(){0.}else{7.}),Align2::LEFT_CENTER,short(&step.name,n),FontId::proportional(12.),label);
                            if !caption.is_empty(){paint.text(area.left_center()+vec2(0.,8.),Align2::LEFT_CENTER,short(&caption,n+2),FontId::proportional(10.5),c.sub);}
                        }
                        choose=row.clicked();
                        edit=crate::widgets::double(&row)&&!recording&&available;
                        let (handle,grip)=ui.allocate_exact_size(vec2(s,height),Sense::drag());
                        for dy in [-3.,0.,3.]{ui.painter().line_segment([handle.center()+vec2(-5.,dy),handle.center()+vec2(5.,dy)],Stroke::new(1.,c.grip));}
                        if !recording&&grip.drag_started(){drag=true;}
                    }).response
                }).inner;
                if drag{self.dragging=Some(index);}
                if let Some(from)=self.dragging&&row.contains_pointer()&&from!=index{
                    ui.painter().hline(row.rect.x_range(),row.rect.bottom(),Stroke::new(2.,c.accent));
                    if ui.input(|i|i.pointer.primary_released()){movement=Some((from,index));}
                }
                if selected&&self.scroll_to{row.scroll_to_me(Some(egui::Align::Center));self.scroll_to=false;}
                if choose&&!recording{self.step=Some(index);}
                if edit{self.step=Some(index);self.edit_selected();}
                if enabled_changed||ask_changed{
                    let s=&mut self.book.current_mut().items[i].steps[index];s.enabled=enabled;s.ask=ask;
                    self.dirty(d);
                }
            }
        }
        if let Some((from,to))=movement{self.move_step(d,from,to);}
    }

    fn edit_selected(&mut self){
        if let Some(s)=self.chosen(){self.dialog=Some(Dialog::Edit(Box::new(Form::edit(s.clone()))));}
    }
    fn copy_step(&mut self,d:&mut Desk){
        if let Some(step)=self.chosen().map(Step::clone_step)&&let Err(e)=self.insert(d,step,self.step.map(|i|i+1)){self.fail(d,e);}
    }
    fn move_step(&mut self,d:&Desk,from:usize,to:usize){
        if let Some(a)=self.book.selected_mut()&&from<a.steps.len()&&to<a.steps.len(){
            let step=a.steps.remove(from);a.steps.insert(to,step);self.step=Some(to);self.scroll_to=true;self.dirty(d);
        }
    }
    fn step_buttons(&mut self,d:&mut Desk,ui:&mut Ui,side:f32){
        ui.horizontal(|ui|{
            let chosen=self.chosen().is_some()&&!self.recording();
            let index=self.step.unwrap_or(0);
            let enabled=self.chosen().is_some_and(Step::available)&&chosen;
            let total=self.book.selected().map_or(0,|r|r.steps.len());
            if button(ui,Icon::Plus,"插入步骤",!self.recording()&&self.book.selected().is_some()&&total<act::MAX_STEPS,side){
                self.dialog=Some(Dialog::Edit(Box::new(Form::new())));
            }
            if button(ui,Icon::Pencil,"编辑步骤",enabled,side){self.edit_selected();}
            if button(ui,Icon::Copy,"复制步骤",chosen&&total<act::MAX_STEPS,side){self.copy_step(d);}
            if button(ui,Icon::ArrowUp,"上移",chosen&&index>0,side){self.move_step(d,index,index-1);}
            if button(ui,Icon::ArrowDown,"下移",chosen&&index+1<total,side){self.move_step(d,index,index+1);}
            if button(ui,Icon::ChevronRight,"单步播放",enabled,side)&&let Err(e)=self.play(d,index,true){self.fail(d,e);}
            if button(ui,Icon::Trash2,"移除选中步骤",chosen,side)&&let Some(a)=self.book.selected_mut(){
                a.steps.remove(index);self.step=index.checked_sub(1);self.dirty(d);
            }
        });
    }
    fn foot(&mut self,d:&mut Desk,ui:&mut Ui,side:f32){
        let recording=self.recording();
        let selected=self.book.selected().is_some();
        let exists=self.book.selected().is_some_and(|a|!a.steps.is_empty());
        ui.horizontal(|ui|{
            if transport(ui,0,recording,false,side){self.end_capture(d);}
            if transport(ui,1,!recording&&selected,recording,side)&&let Err(e)=self.start_capture(d){self.fail(d,e);}
            if transport(ui,2,!recording&&exists,self.player.is_some(),side)&&let Err(e)=self.play(d,0,false){self.fail(d,e);}
            if button(ui,Icon::File,"新建动作",!recording&&self.book.count()<act::MAX_RECIPES,side){
                self.dialog=Some(Dialog::Properties(Settings::new(self,false,false)));
            }
            if button(ui,Icon::Settings2,"动作选项",!recording&&selected,side){self.dialog=Some(Dialog::Properties(Settings::edit(self,false)));}
            if button(ui,Icon::FolderInput,"批处理",!recording&&selected,side){self.dialog=Some(Dialog::Batch);}
            if button(ui,Icon::Trash2,"删除动作",!recording&&selected,side){self.dialog=Some(Dialog::Delete(false));}
        });
    }
}
