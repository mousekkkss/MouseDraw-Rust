use super::*;
use egui::{Align,Layout,UiBuilder,ScrollArea,StrokeKind};
use egui::text::{CCursor,CCursorRange};
pub(super) fn child(ui:&mut Ui,id:&'static str,rect:Rect)->Ui{
    let mut result=ui.new_child(UiBuilder::new().id_salt(id).max_rect(rect).layout(Layout::top_down(Align::Min)));
    result.set_clip_rect(ui.clip_rect().intersect(rect));
    result
}
fn selected_button(ui:&mut Ui,symbol:Icon,title:&str,allowed:bool,side:f32)->bool{
    if allowed{return widgets::icon(ui,symbol,title,false,side).clicked();}
    ui.add_enabled_ui(false,|ui|{widgets::icon(ui,symbol,title,false,side);});
    false
}

impl Dialog{
    pub(super) fn area(&mut self,ui:&mut Ui,small:bool)->bool{
        let before=self.selection;
        let mut body=self.spec.value.clone();
        let format=FontId::proportional(if small{16.}else{18.});
        let id=ui.make_persistent_id("body-input");
        if self.focus{
            ui.memory_mut(|m|m.request_focus(id));
            self.focus=false;
        }
        let height=ui.available_height().max(22.);
        let width=(ui.available_width()-2.).max(42.);
        let mut typed=false;
        ScrollArea::vertical().id_salt("type-input").max_height(height).auto_shrink([false,false]).show(ui,|ui|{
            let mut output=egui::TextEdit::multiline(&mut body)
                .id(id).desired_rows(if small{2}else{3}).desired_width(width).min_size(vec2(0.,height-2.))
                .char_limit(65536).margin(egui::Margin::symmetric(if small{6}else{10},if small{4}else{8}))
                .font(format).hint_text("输入文字…").show(ui);
            typed=output.response.changed();
            self.body_focus=output.response.has_focus()||ui.memory(|m|m.focused().is_none());
            if typed{
                let normalized=body.replace("\r\n","\n").replace('\r',"\n");
                if text::units(&normalized)<=65536{
                    self.spec.replace(normalized,before);
                }else{self.message="文字过长，请分成多个图层".into();self.reselect=true;}
            }
            if self.reselect{
                let [a,b]=self.selection.chars(&self.spec.value);
                output.state.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(a),CCursor::new(b))));
                output.state.store(ui.ctx(),output.response.id);
                self.reselect=false;
            }else if (output.response.has_focus()||output.response.clicked()||typed)
                &&let Some(r)=output.cursor_range{
                self.selection=Range::from_chars(&self.spec.value,r.primary.ccursor.index,r.secondary.ccursor.index);
            }
        });
        typed
    }
    pub(super) fn selection_bar(&mut self,ui:&mut Ui,copied:&mut Option<Character>){
        let side=if ui.max_rect().width()>345.{31.}else{26.};
        let r=self.selection;
        ui.spacing_mut().item_spacing.x=3.;
        ui.horizontal_centered(|ui|{
            let selected=if r.partial(&self.spec.value){format!("已选 {} 字",r.slice(&self.spec.value).chars().count())}else{"全部文字".into()};
            ui.label(RichText::new(selected).size(13.).strong());
            let c=widgets::color(ui);
            if ui.button(RichText::new("全选").size(12.).color(c.accent)).clicked(){
                self.select(Range::new(0,text::units(&self.spec.value)));
            }
            ui.add_space((ui.available_width()-3.*side-16.).max(0.));
            if widgets::icon(ui,Icon::Copy,"复制字符格式",false,side).clicked(){*copied=Some(self.spec.selected_character(r));}
            if selected_button(ui,Icon::CopyPlus,"粘贴字符格式",copied.is_some(),side)&&let Some(p)=copied.as_ref(){
                self.spec.set_character(r,CharacterPatch::full(p));
            }
            if selected_button(ui,Icon::Eraser,"清除局部格式",!self.spec.runs.is_empty()||!self.spec.paragraphs.is_empty(),side){
                self.spec.clear_format(r);
            }
        });
    }
    fn editor(&mut self,d:&mut Desk,ui:&mut Ui,copied:&mut Option<Character>,compact:bool,mobile:bool)->bool{
        let rect=ui.max_rect();
        let c=widgets::color(ui);
        let pad=if compact{10.}else{16.};
        let mut content=rect.shrink2(vec2(pad,0.));
        content.max.y-=if mobile{7.}else{pad};
        let selection_h=if compact{36.}else{43.};
        let text_h=if mobile{54.}else if compact{(rect.height()*0.15).clamp(44.,87.)}else{(rect.height()*0.16).clamp(76.,112.)};
        if self.locked||!self.preview.problem.is_empty()||!self.message.is_empty(){
            let hint=if self.locked{LOCKED}else if !self.message.is_empty(){self.message.as_str()}else{&self.preview.problem};
            let note=Rect::from_min_max(content.left_bottom()-vec2(0.,28.),content.max);
            let mut warning=child(ui,"type-warning",note);
            if warning.add_sized(note.size(),egui::Button::new(RichText::new(hint).size(12.).color(c.accent)).fill(c.pink).truncate())
                .on_hover_text(hint).clicked(){self.tab=5;}
            content.max.y-=32.;
        }
        let field=Rect::from_min_max(content.left_bottom()-vec2(0.,text_h),content.max);
        let selection=Rect::from_min_max(field.min-vec2(0.,selection_h),field.right_top());
        let preview=Rect::from_min_max(content.min,selection.right_top());
        if preview.height()>35.{
            self.preview.show(&mut child(ui,"type-preview",preview),&mut self.spec,self.serial,d.editor.doc().dimensions(),self.fixed);
        }
        ui.painter().hline(selection.x_range(),selection.top(),Stroke::new(1.,c.edge));
        self.selection_bar(&mut child(ui,"type-selected",selection),copied);
        self.area(&mut child(ui,"type-content",field),compact)
    }
    fn settings(&mut self,d:&mut Desk,ui:&mut Ui,library:&mut library::Library,compact:bool){
        let c=widgets::color(ui);
        let outer=ui.max_rect();
        let h=if compact{41.}else{52.};
        let head=Rect::from_min_size(outer.min,vec2(outer.width(),h));
        let tabs=["字符","段落","变形","路径","样式","字体"];
        let step=(head.width()-16.)/tabs.len() as f32;
        ui.painter().hline(outer.x_range(),head.bottom(),Stroke::new(1.,c.edge));
        for (i,title) in tabs.iter().enumerate(){
            let rect=Rect::from_min_size(head.min+vec2(8.+step*i as f32,0.),vec2(step,h));
            let response=ui.interact(rect,ui.make_persistent_id(("type-page",i)),Sense::click());
            if response.clicked(){self.tab=i;self.controls.notice.clear();}
            let color=if i==self.tab||response.hovered(){c.accent}else{c.sub};
            ui.painter().text(rect.center(),Align2::CENTER_CENTER,*title,FontId::proportional(13.),color);
            if self.tab==i{ui.painter().hline(rect.shrink2(vec2(step*0.16,0.)).x_range(),rect.bottom(),Stroke::new(2.,color));}
        }
        let rect=Rect::from_min_max(head.left_bottom()+vec2(0.,2.),outer.max);
        let mut body=child(ui,"type-pane",rect);
        ScrollArea::vertical().id_salt(("type-controls",self.tab)).auto_shrink([false,false]).show(&mut body,|ui|{
            egui::Frame::new().inner_margin(if compact{11.}else{17.}).show(ui,|ui|{
                self.controls.show(d,ui,&mut self.spec,self.selection,&mut self.tab,self.fixed,self.preview.paths(),library);
                if let Some(range)=self.controls.selection.take(){self.select(range);}
            });
        });
    }
    fn actions(&mut self,ui:&mut Ui,small:bool,library:&library::Library)->bool{
        let mut close=false;
        let side=if small{27.}else{32.};
        let width=ui.available_width();
        ui.spacing_mut().item_spacing.x=if small{3.}else{8.};
        ui.horizontal_centered(|ui|{
            ui.add_space(if small{5.}else{13.});
            if selected_button(ui,Icon::Undo2,"撤销文字调整",self.cursor!=0,side){self.step(-1);}
            if selected_button(ui,Icon::Redo2,"重做文字调整",self.cursor+1<self.history.len(),side){self.step(1);}
            if selected_button(ui,Icon::RotateCcw,"恢复文字初始设置",self.spec!=*self.initial,side){
                self.spec=(*self.initial).clone();self.select(Range::default());self.record("");
            }
            let hint=width>664.;
            let actions=if small{149.}else{207.};
            ui.add_space((ui.available_width()-actions-if hint{127.}else{0.}).max(0.));
            if hint{ui.small("Ctrl + Enter 应用");ui.add_space(8.);}
            let height=if small{30.}else{36.};
            if ui.add_sized([if small{57.}else{77.},height],egui::Button::new("取消")).clicked(){close=true;}
            let allow=!self.locked&&!self.spec.value.trim().is_empty()&&!library.picking()&&self.saving.is_none();
            let btn=egui::Button::new(RichText::new("应用").strong().color(C::WHITE))
                .min_size(vec2(if small{69.}else{94.},height)).fill(C::from_rgb(170,26,43)).corner_radius(4.);
            if ui.add_enabled(allow,btn).clicked(){self.save_requested=true;}
        });
        close
    }
    pub(super) fn show(&mut self,d:&mut Desk,ctx:&Context,library:&mut library::Library,clipboard:&mut Option<Character>)->bool{
        if d.creative_active()&&!self.creative.classic{return self.creative_form(d,ctx,library,clipboard);}
        let screen=ctx.screen_rect().size();
        let mobile=screen.x<=570.;
        let compact=screen.x<=900.||screen.y<=650.;
        let gap=if mobile{0.}else if compact{14.}else{32.};
        let w=(screen.x-gap).clamp(230.,1052.);
        let h=(screen.y-gap).clamp(228.,726.);
        let mut close=false;
        let old=self.serial;
        let response=egui::Modal::new("typography-modal".into()).frame(egui::Frame::NONE).show(ctx,|ui|{
            let c=widgets::color(ui);
            let (bounds,_)=ui.allocate_exact_size(vec2(w,h),Sense::hover());
            ui.painter().rect_filled(bounds,if mobile{0.}else{8.},c.sheet);
            ui.painter().rect_stroke(bounds,7.,Stroke::new(1.,c.edge),StrokeKind::Inside);
            let header_h=if h<415.{31.}else if compact{42.}else{54.};
            let footer_h=if compact{45.}else{57.};
            let header=Rect::from_min_size(bounds.min,vec2(w,header_h));
            let title=if self.layer.is_some(){"编辑文字"}else{"添加文字"};
            ui.painter().text(header.left_center()+vec2(16.,0.),Align2::LEFT_CENTER,title,FontId::proportional(16.),c.text);
            ui.painter().text(header.left_center()+vec2(92.,0.),Align2::LEFT_CENTER,"Typography",FontId::proportional(12.),c.sub);
            let footer=Rect::from_min_max(bounds.left_bottom()-vec2(0.,footer_h),bounds.max);
            for at in [header.bottom(),footer.top()]{ui.painter().hline(bounds.x_range(),at,Stroke::new(1.,c.edge));}
            let content=Rect::from_min_max(header.left_bottom(),footer.right_top());
            let mut editor=content;let mut settings=content;
            if mobile{
                editor.max.y=content.top()+(content.height()*0.49).max(197.).min((content.height()-110.).max(90.));
                settings.min.y=editor.bottom()+1.;
                ui.painter().hline(content.x_range(),editor.bottom(),Stroke::new(1.,c.edge));
            }else{
                let right=if w<690.{(w*0.5).max(283.)}else if compact{(w/2.43).max(309.)}else{(w/2.55).max(338.)};
                editor.max.x-=right;settings.min.x=editor.right()+1.;
                ui.painter().vline(editor.right(),content.y_range(),Stroke::new(1.,c.edge));
            }
            let typed=self.editor(d,&mut child(ui,"type-editor",editor),clipboard,compact,mobile);
            self.settings(d,&mut child(ui,"type-options",settings),library,compact);
            let key=if typed{"typing"}else if ui.input(|i|i.pointer.any_down()){"drag"}else{""};
            self.record(key);
            close=self.actions(&mut child(ui,"type-footer",footer),compact,library);
        });
        if old!=self.serial||self.save_requested||self.reselect||library.requested(){ctx.request_repaint();}
        if close{return false;}
        if response.should_close()&&!library.picking(){return library.back();}
        true
    }
}
