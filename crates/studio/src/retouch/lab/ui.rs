use super::*;
use crate::dock::chrome::{Chrome,cell,section,label};
use crate::retouch::healing::{pick,adaptation};
use crate::retouch::ui::range;
use egui::{Align,Align2,FontId,Key,Layout,Sense};

impl Lab{
    fn reset_view(&mut self){self.zoom=1.;self.pan=egui::Vec2::ZERO;self.split=0.5;}
    fn undo(&mut self,redo:bool,d:&Desk){
        if self.history.step(redo){self.before=false;self.schedule(d.now);}
    }
    fn keys(&mut self,d:&Desk,ctx:&Context){
        if ctx.wants_keyboard_input()||self.writing.is_some(){return}
        let (modifiers,pressed)=ctx.input(|i|(i.modifiers,i.keys_down.clone()));
        if modifiers.ctrl||modifiers.command{
            if ctx.input(|i|i.key_pressed(Key::Z)){self.undo(modifiers.shift,d);}
            if ctx.input(|i|i.key_pressed(Key::Y)){self.undo(true,d);}
            return
        }
        for (key,tool)in [(Key::B,Tool::Include),(Key::E,Tool::Exclude),(Key::T,Tool::Add),(Key::X,Tool::Erase),(Key::H,Tool::Hand)]{
            if pressed.contains(&key){self.tool=tool;}
        }
        if ctx.input(|i|i.key_pressed(Key::OpenBracket)){self.diameter=(self.diameter/1.2).max(1.);}
        if ctx.input(|i|i.key_pressed(Key::CloseBracket)){self.diameter=(self.diameter*1.2).min(1200.);}
    }
    fn controls(&mut self,ui:&mut Ui,d:&Desk,compact:bool){
        let mut o=self.history.edit.o.clone();
        ui.horizontal_wrapped(|ui|{
            ui.selectable_value(&mut self.settings,false,"取样区域");
            ui.selectable_value(&mut self.settings,true,"填充设置");
        });
        ui.separator();
        egui::ScrollArea::vertical().id_salt("content-settings").auto_shrink([false,false]).show(ui,|ui|{
            if !self.settings{
                ui.horizontal_wrapped(|ui|{
                    ui.label("取样");
                    pick(ui,"取样区域",&mut o.area,&[(Area::Auto,"自动"),(Area::Rectangle,"矩形"),(Area::Custom,"自定义")]);
                });
                if o.area==Area::Rectangle{ui.add(egui::Slider::new(&mut o.margin,0..=2400).text("边距").suffix(" px"));}
                ui.horizontal_wrapped(|ui|{
                    ui.checkbox(&mut o.show,"显示取样区域");
                    ui.color_edit_button_srgb(&mut o.overlay);
                });
                ui.add_enabled(o.show,egui::Slider::new(&mut o.opacity,0..=100).text("不透明度").suffix("%"));
                ui.checkbox(&mut o.excluded,"显示排除区域");
                ui.separator();
                ui.small("红色标记要填充的区域。用取样画笔修正可用来源，按空格可平移。");
                if ui.button("清除取样标记").clicked(){
                    let mut next=self.history.edit.clone();next.marks.retain(|m|m.target);
                    self.history.push(next,None);self.schedule(d.now);
                }
                if ui.button("还原修复范围").clicked(){
                    let mut next=self.history.edit.clone();next.marks.retain(|m|!m.target);
                    self.history.push(next,None);self.schedule(d.now);
                }
            }else{
                ui.horizontal_wrapped(|ui|{ui.label("来源");range(ui,&mut o.settings.range);});
                ui.checkbox(&mut o.settings.ignore_adjust,"忽略调整层");
                ui.separator();adaptation(ui,&mut o.settings,false);
                ui.horizontal_wrapped(|ui|{
                    if ui.button("重新取样").clicked(){o.settings.seed=o.settings.seed.wrapping_add(1);}
                    ui.weak(format!("取样序号 {}",o.settings.seed));
                });
            }
            if !compact{
                ui.separator();
                ui.strong("输出到");
                ui.radio_value(&mut self.output,Output::New,"新建图层");
                ui.radio_value(&mut self.output,Output::Current,"当前图层");
                ui.radio_value(&mut self.output,Output::Duplicate,"复制图层");
            }
            ui.separator();
            ui.weak(format!("预览取样 {} 像素",self.stats[0]));
            ui.weak(format!("预览填充 {} 像素",self.stats[1]));
        });
        if o!=self.history.edit.o{
            let mut next=self.history.edit.clone();next.o=o;self.history.push(next,Some(d.now));self.schedule(d.now);
        }
    }
    fn mark(&mut self,d:&Desk){
        if let Some(data)=self.draw.take(){
            let mut next=self.history.edit.clone();
            let count:usize=next.marks.iter().map(|m|m.points.len()).sum();
            if next.marks.len()>=1024||count+data.points.len()>262_144{self.warning="修复标记过多，请分批处理".into();return}
            next.marks.push(Arc::new(data));
            self.history.push(next,None);self.schedule(d.now);
        }
    }
    fn board(&mut self,ui:&mut Ui,d:&Desk,r:Rect){
        let colors=Chrome::from_visuals(ui.visuals());
        let pointer=ui.interact(r,"content-view".into(),Sense::click_and_drag());
        let brush=self.tool!=Tool::Hand&&!ui.input(|i|i.key_down(Key::Space));
        let painter=ui.painter().with_clip_rect(r);
        painter.rect_filled(r,5.,colors.mist);
        let [w,h]=d.editor.doc().dimensions().map(|v|v as f32);
        let fit=((r.width()-14.)/w).min((r.height()-14.)/h).max(1e-5);
        if pointer.hovered(){
            ui.ctx().set_cursor_icon(if brush{egui::CursorIcon::Crosshair}else{egui::CursorIcon::Grab});
            let zoom=ui.input(|i|i.smooth_scroll_delta.y);
            if zoom!=0.&&let Some(p)=ui.input(|i|i.pointer.hover_pos()){
                let old=self.zoom;self.zoom=(old*(zoom*0.0025).exp()).clamp(0.25,16.);
                self.pan+=(p-r.center()-self.pan)*(1.-self.zoom/old);
            }
        }
        let scale=fit*self.zoom;
        let dims=vec2(w,h)*scale;
        let limits=(dims+r.size())*0.48;
        self.pan=self.pan.max(-limits).min(limits);
        let image=Rect::from_center_size(r.center()+self.pan,dims);
        let split=image.left()+self.split*image.width();
        if let Some(textures)=&self.images{
            let tex=if self.before{&textures.original}else if self.view==View::Sample{&textures.sample}
                else{textures.result.as_ref().unwrap_or(&textures.sample)};
            let uv=Rect::from_min_max(Pos2::ZERO,pos2(1.,1.));
            painter.image(tex.id(),image,uv,C::WHITE);
            if self.view==View::Compare&&!self.before&&textures.result.is_some(){
                let left=Rect::from_min_max(image.min,pos2(split,image.bottom()));
                painter.with_clip_rect(r.intersect(left)).image(textures.sample.id(),image,uv,C::WHITE);
                painter.vline(split,image.y_range(),Stroke::new(1.5,C::WHITE));
                painter.circle_filled(pos2(split,image.center().y),7.,colors.accent);
                for (v,label)in [(image.left()+9.,"取样"),(split+9.,"结果")]{
                    let at=pos2(v,image.top()+8.);
                    painter.rect_filled(Rect::from_min_size(at,vec2(44.,22.)),4.,C::from_black_alpha(153));
                    painter.text(at+vec2(22.,11.),Align2::CENTER_CENTER,label,FontId::proportional(13.),C::WHITE);
                }
            }
        }else{painter.text(r.center(),Align2::CENTER_CENTER,"正在准备取样",FontId::proportional(15.),colors.sub);}
        let point=|p:Pos2|{let q=(p-image.min)/scale;[q.x.clamp(0.,w),q.y.clamp(0.,h)]};
        let pointer_pos=pointer.interact_pointer_pos();
        if (pointer.drag_started()||pointer.clicked())&&let Some(v)=pointer_pos{
            let begin=if pointer.drag_started(){ui.input(|i|i.pointer.press_origin()).unwrap_or(v)}else{v};
            self.divider=self.view==View::Compare&&(begin.x-split).abs()<=7.&&image.contains(begin)&&!self.before;
            self.panning=!self.divider&&(!brush||!image.contains(begin));
            if !self.divider&&!self.panning{
                let tool=self.tool;
                self.draw=Some(Mark{radius:self.diameter*0.5,add:tool.positive()^ui.input(|i|i.modifiers.alt),
                    target:tool.target(),points:vec![point(begin)]});
                self.before=false;
            }
        }
        if pointer.dragged()||pointer.drag_stopped(){
            if self.panning{self.pan+=pointer.drag_delta();}
            if self.divider&&let Some(p)=pointer_pos{self.split=((p.x-image.left())/image.width()).clamp(0.,1.);}
            if let Some(mark)=&mut self.draw&&let Some(p)=pointer_pos{
                let q=point(p);let b=mark.points.last().unwrap();
                if mark.points.len()<8192&&((q[0]-b[0]).hypot(q[1]-b[1])*scale>=0.55||pointer.drag_stopped()){mark.points.push(q);}
            }
        }
        if let Some(m)=&self.draw{
            let points=m.points.iter().map(|q|image.min+vec2(q[0],q[1])*scale).collect::<Vec<_>>();
            let c=if m.target{C::from_rgba_unmultiplied(221,55,81,149)}else{C::from_rgba_unmultiplied(23,186,131,138)};
            let color=if m.add{c}else{C::from_white_alpha(146)};
            let thickness=(m.radius*scale*2.).max(1.);
            painter.circle_filled(points[0],thickness*0.5,color);
            if points.len()>1{painter.add(egui::Shape::line(points,Stroke::new(thickness,color)));}
        }
        if pointer.drag_stopped()||pointer.clicked(){self.panning=false;self.divider=false;self.mark(d);}
        if pointer.hovered()&&brush&&let Some(p)=ui.input(|i|i.pointer.hover_pos()){
            let radius=(self.diameter*scale*0.5).max(1.);
            painter.circle_stroke(p,radius,Stroke::new(2.5,C::BLACK));
            painter.circle_stroke(p,radius,Stroke::new(1.,C::WHITE));
        }
    }
    fn tools(&mut self,ui:&mut Ui,compact:bool,d:&Desk){
        egui::ScrollArea::horizontal().auto_shrink([false,false]).id_salt("content-tools").show(ui,|ui|{
            ui.horizontal_centered(|ui|{
                for (tool,key)in [(Tool::Include,"B"),(Tool::Exclude,"E"),(Tool::Add,"T"),(Tool::Erase,"X"),(Tool::Hand,"H")]{
                    if ui.selectable_value(&mut self.tool,tool,tool.title()).on_hover_text(key).clicked()&&tool!=Tool::Hand{self.view=View::Sample;}
                }
                ui.add(egui::DragValue::new(&mut self.diameter).range(1.0..=1200.).suffix(" px"));
                if compact{
                    if icon(ui,Icon::Undo2,"撤销",false,29.).clicked(){self.undo(false,d);}
                    if icon(ui,Icon::Redo2,"重做",false,29.).clicked(){self.undo(true,d);}
                }
            });
        });
    }
    pub(super) fn window(&mut self,d:&Desk,ctx:&Context){
        self.keys(d,ctx);
        let c=Chrome::from_visuals(&ctx.style().visuals);
        let mut close=false;let mut apply=false;
        let modal=egui::Modal::new("content-aware-fill".into()).frame(egui::Frame::new().fill(c.sheet).corner_radius(8.)).show(ctx,|ui|{
            let size=(ctx.screen_rect().size()-vec2(12.,12.)).min(vec2(1252.,882.)).max(vec2(245.,245.));
            let r=ui.allocate_exact_size(size,Sense::hover()).0;
            let narrow=r.width()<795.||r.width()<r.height()*0.86;
            let stack=narrow&&r.height()>465.;
            let top=cell(r.left(),r.top(),r.width(),42.);
            ui.painter().hline(r.left()..=r.left()+r.width()*0.23,r.top()+1.,Stroke::new(2.5,C::from_rgb(164,40,57)));
            ui.painter().hline(r.x_range(),top.bottom(),Stroke::new(1.,c.edge));
            let mut head=section(ui,"content-title",top.shrink2(vec2(8.,2.)));
            head.horizontal_centered(|ui|{
                ui.strong("内容识别填充");
                if r.width()>525.{ui.weak("CONTENT-AWARE FILL");}
                ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
                    close=icon(ui,Icon::X,"关闭",false,31.).clicked();
                    if !narrow{
                        if icon(ui,Icon::Redo2,"重做",false,30.).clicked(){self.undo(true,d);}
                        if icon(ui,Icon::Undo2,"撤销",false,30.).clicked(){self.undo(false,d);}
                    }
                    if self.busy(){ui.spinner();}
                });
            });
            let footer=cell(r.left(),r.bottom()-46.,r.width(),46.);
            let mut body=Rect::from_min_max(pos2(r.left()+9.,top.bottom()+4.),pos2(r.right()-9.,footer.top()-3.));
            if self.writing.is_some(){ui.disable();}
            let mut panel=body;
            if stack{panel.min.y=body.top()+body.height()*0.62;body.max.y=panel.top()-5.;}
            else{panel.min.x=body.right()-(body.width()*0.35).clamp(167.,287.);body.max.x=panel.left()-7.;}
            let mut t=section(ui,"content-tools-row",cell(body.left(),body.top(),body.width(),37.));
            self.tools(&mut t,narrow,d);
            let bottom=cell(body.left(),body.bottom()-37.,body.width(),37.);
            let board=Rect::from_min_max(pos2(body.left(),body.top()+38.),pos2(body.right(),bottom.top()-2.));
            if board.is_positive(){self.board(ui,d,board);}
            let mut actions=section(ui,"content-view-options",bottom);
            actions.horizontal_centered(|ui|{
                if body.width()>421.{
                    for (v,title) in [(View::Sample,"取样"),(View::Compare,"对比"),(View::Result,"结果")]{ui.selectable_value(&mut self.view,v,title);}
                }else{pick(ui,"视图",&mut self.view,&[(View::Sample,"取样"),(View::Compare,"对比"),(View::Result,"结果")]);}
                if icon(ui,Icon::Eye,"查看原图",self.before,27.).clicked(){self.before=!self.before;}
                if ui.button("适合").clicked(){self.reset_view();}
                if body.width()>305.{
                    let mut z=self.zoom*100.;
                    if ui.add(egui::DragValue::new(&mut z).range(25.0..=1600.).suffix("%")).changed(){self.zoom=z*0.01;}
                }
            });
            let mut controls=section(ui,"content-page",panel);
            self.controls(&mut controls,d,narrow);
            if !self.warning.is_empty(){
                let area=cell(board.left()+3.,board.bottom()-29.,board.width()-6.,26.);
                ui.painter().rect_filled(area,4.,c.pink);label(ui,area.shrink2(vec2(5.,0.)),&self.warning,12.,c.accent);
            }
            ui.painter().hline(footer.x_range(),footer.top(),Stroke::new(1.,c.edge));
            let mut bar=section(ui,"content-commands",footer.shrink2(vec2(8.,3.)));
            bar.horizontal_centered(|ui|{
                if narrow{pick(ui,"输出到",&mut self.output,&[(Output::New,"新建图层"),(Output::Current,"当前图层"),(Output::Duplicate,"复制图层")]);}
                if r.width()>433.&&ui.button("恢复默认").clicked(){
                    self.history.push(Edit::default(),None);self.schedule(d.now);self.reset_view();
                }
                ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
                    let valid=self.valid&&!self.busy()&&self.draw.is_none();
                    apply=ui.add_enabled(valid,egui::Button::new("确定").fill(c.pink)).clicked();
                    close|=ui.button("取消").clicked();
                    if self.writing.is_some(){ui.weak("正在处理原图");}
                });
            });
        });
        if close||modal.should_close(){self.cancel();return}
        if apply&&let Err(e)=self.apply(d){self.warning=e;}
    }
}
