use super::*;
mod keys;
fn tools()->[(Key,Tool,Icon,&'static str);9]{
    [(Key::C,Tool::Define,Icon::PenTool,"创建平面  C"),
     (Key::V,Tool::Edit,Icon::MousePointer2,"编辑平面  V"),
     (Key::M,Tool::Select,Icon::Scan,"平面选框  M"),
     (Key::T,Tool::Paste,Icon::ImagePlus,"透视贴图  T"),
     (Key::B,Tool::Paint,Icon::Brush,"透视画笔  B"),
     (Key::E,Tool::Erase,Icon::Eraser,"擦除绘制  E"),
     (Key::S,Tool::Clone,Icon::Stamp,"仿制图章  S"),
     (Key::R,Tool::Measure,Icon::Ruler,"测量  R"),
     (Key::H,Tool::Hand,Icon::Hand,"平移  H")]
}
impl Panel{
    fn fit_view(&mut self){self.zoom=1.;self.pan=Vec2::ZERO;}
    pub(in crate::retouch) fn escape(&mut self){
        if self.intent{return}
        if self.gesture.take().is_some(){return}
        if !self.pending.is_empty(){self.pending.clear();self.warning.clear();return}
        if self.pen.sampling{self.pen.sampling=false;return}
        if let Some(t)=self.task.take(){
            t.cancel();self.notice="操作已停止，仍可继续编辑平面".into();return
        }
        self.cancel();
    }
    fn tools(&mut self,ui:&mut Ui,d:&Desk,width:f32){
        egui::ScrollArea::horizontal().id_salt("vp-tools-scroll").show(ui,|ui|{
            ui.horizontal_centered(|ui|{
                ui.spacing_mut().item_spacing.x=3.;
                let side=if d.android{36.}else{((width-29.)/10.).clamp(27.,34.)};
                for (_,mode,image,title)in tools(){
                    let button=icon(ui,image,title,self.tool==mode,side);
                    if button.clicked(){self.select(mode);}
                    if crate::widgets::double(&button)&&mode==Tool::Hand{self.fit_view();}
                    if crate::widgets::double(&button)&&mode==Tool::Define{
                        let [w,h]=self.size;
                        let q=CORNERS.map(|pt|Point::new(pt.x*w as f64,pt.y*h as f64));
                        self.edit(d,|v|{v.scene.book.add([w,h],Some(q))?;v.activate();Ok(())});
                        if self.warning.is_empty(){self.select(Tool::Edit);}
                    }
                }
                ui.add_space((width-(side+3.)*10.).max(0.));
                if icon(ui,if self.hidden{Icon::EyeOff}else{Icon::Eye},"显示平面和选框  Ctrl+H",!self.hidden,side).clicked(){self.hidden=!self.hidden}
            });
        });
    }
    fn status(&mut self,ui:&mut Ui,width:f32){
        ui.horizontal_centered(|ui|{
            ui.spacing_mut().item_spacing.x=4.;
            if icon(ui,Icon::Minus,"缩小",false,27.).clicked(){self.zoom=(self.zoom/1.25).max(0.15)}
            if ui.button(format!("{:.0}%",self.scale*100.)).on_hover_text("原始尺寸").clicked(){
                self.zoom=(self.zoom/self.scale).clamp(0.15,32.);
            }
            if icon(ui,Icon::Plus,"放大",false,27.).clicked(){self.zoom=(self.zoom*1.25).min(32.)}
            if ui.button("适合").clicked(){self.fit_view();}
            if width>330.{
                let mode=tools().into_iter().find_map(|(_,t,_,v)|(self.tool==t).then_some(v)).unwrap_or("");
                ui.weak(mode);
            }
            if width>500.{ui.weak("按住 X 查看原图");}
        });
    }
    pub(super) fn window(&mut self,d:&mut Desk,ctx:&Context){
        let mut apply=match self.keys(d,ctx){Ok(a)=>a,Err(e)=>{self.warning=e;false}};
        let mut close=false;
        let c=Chrome::from_visuals(&ctx.style().visuals);
        let result=egui::Modal::new("viewpoint".into()).frame(egui::Frame::new().fill(c.sheet).corner_radius(9.)).show(ctx,|ui|{
            let size=(ctx.screen_rect().size()-vec2(12.,12.)).min(vec2(1156.,780.)).max(vec2(260.,244.));
            let r=ui.allocate_exact_size(size,Sense::hover()).0;
            let stack=r.height()>475.&&(r.width()<737.||r.width()<r.height()*0.9);
            let narrow=stack||r.width()<807.;
            let header=cell(r.left(),r.top(),r.width(),42.);
            let footer=cell(r.left(),r.bottom()-47.,r.width(),47.);
            ui.painter().hline(header.x_range(),header.bottom(),Stroke::new(1.,c.edge));
            ui.painter().hline(footer.x_range(),footer.top(),Stroke::new(1.,c.edge));
            ui.painter().hline(r.left()+5.0..=r.left()+r.width()*0.24,r.top()+1.,Stroke::new(2.5,C::from_rgb(165,37,58)));
            let mut title=section(ui,"vp-title",header.shrink2(vec2(12.,3.)));
            title.horizontal_centered(|ui|{
                ui.strong("消失点");if r.width()>339.{ui.weak("VANISHING POINT");}
                ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
                    close=icon(ui,Icon::X,"关闭",false,31.).clicked();
                    if self.busy(){ui.spinner();}
                    if !self.notice.is_empty()&&r.width()>612.{ui.weak(&self.notice);}
                });
            });
            let mut board=Rect::from_min_max(pos2(r.left()+10.,header.bottom()+7.),pos2(r.right()-10.,footer.top()-6.));
            let mut panel=board;
            if stack{
                panel.min.y=board.top()+board.height()*0.59;
                board.max.y=panel.top()-5.;
                ui.painter().hline(panel.x_range(),panel.top()-2.,Stroke::new(1.,c.edge));
            }else{
                let width=if narrow{(board.width()*0.41).clamp(166.,290.)}else{(board.width()*0.31).clamp(298.,358.)};
                panel.min.x=board.right()-width;
                board.max.x=panel.left()-19.;
                ui.painter().vline(panel.left()-9.,board.y_range(),Stroke::new(1.,c.edge));
            }
            let viewport=Rect::from_min_max(pos2(board.left(),board.top()+43.),pos2(board.right(),board.bottom()-36.));
            let mut buttons=section(ui,"vp-tools",cell(board.left(),board.top(),board.width(),40.));
            let mut status=section(ui,"vp-status",cell(board.left(),board.bottom()-33.,board.width(),32.));
            let mut controls=section(ui,"vp-inspector",panel);
            if self.blocked(){buttons.disable();controls.disable();status.disable();}
            self.tools(&mut buttons,d,board.width());
            if viewport.is_positive(){self.board(ui,d,viewport);}
            self.status(&mut status,board.width());
            self.controls(&mut controls,d);
            let warning=!self.warning.is_empty();
            if warning||!self.notice.is_empty()&&r.width()<=612.{
                let area=cell(viewport.left()+4.,viewport.bottom()-30.,(viewport.width()-8.).max(12.),26.);
                ui.painter().rect_filled(area,4.,if warning{c.pink}else{c.sheet});
                label(ui,area.shrink2(vec2(5.,0.)),if warning{&self.warning}else{&self.notice},12.,if warning{c.accent}else{c.text});
            }
            let mut actions=section(ui,"vp-footer",footer.shrink2(vec2(10.,3.)));
            actions.horizontal_centered(|ui|{
                ui.spacing_mut().item_spacing.x=4.;
                let enabled=!self.blocked();
                ui.add_enabled_ui(enabled,|ui|{
                    if icon(ui,Icon::Undo2,"撤销消失点操作",false,31.).clicked(){self.step(d,false)}
                    if icon(ui,Icon::Redo2,"重做消失点操作",false,31.).clicked(){self.step(d,true)}
                    if r.width()>490.{
                        let mut flags=self.history.edit.scene.book.clone();
                        let grid=ui.checkbox(&mut flags.show_grid,"网格").changed();
                        let marks=ui.checkbox(&mut flags.show_gauges,"测量").changed();
                        if grid||marks{self.edit(d,|e|{e.scene.book=flags;Ok(())});}
                    }
                });
                ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
                    let text=if self.task.is_some(){"处理中"}else if r.width()<343.{"应用"}else{"应用消失点"};
                    let text=egui::RichText::new(text).color(c.accent).strong();
                    apply|=ui.add_enabled(enabled&&self.gesture.is_none(),egui::Button::new(text).fill(c.pink).min_size(vec2(59.,34.))).clicked();
                    close|=ui.add_enabled(!self.intent,egui::Button::new(if self.task.is_some(){"停止"}else{"取消"}).min_size(vec2(49.,34.))).clicked();
                });
            });
        });
        if close||result.should_close(){self.escape();return}
        if apply&&let Err(e)=self.submit(d,Task::Commit){self.warning=e;}
    }
}
