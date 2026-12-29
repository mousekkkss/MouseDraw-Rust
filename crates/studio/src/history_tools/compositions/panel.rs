use super::*;
use crate::dock::chrome::glyph;
use egui::{Align,Align2,Key,Layout,ScrollArea,Sense,Stroke,UiBuilder,pos2};
use widgets::{color,icon};

fn summary(f:Flags)->String{
    [(f.visibility,"可见性"),(f.position,"位置"),(f.appearance,"外观与图层样式"),(f.objects,"智能对象中的复合")]
        .into_iter().filter_map(|(on,s)|on.then_some(s)).collect::<Vec<_>>().join(" · ")
}
fn previous_name(smart:bool)->&'static str{if smart{"源文档当前状态"}else{"上次文档状态"}}
fn active(ui:&mut Ui,title:&str,enabled:bool)->bool{
    ui.add_enabled(enabled,egui::Button::new(RichText::new(title).color(C::WHITE))
        .fill(C::from_rgb(170,26,43)).corner_radius(4.).min_size(vec2(78.,33.))).clicked()
}
fn tool(ui:&mut Ui,i:Icon,hint:&str,enabled:bool,size:f32)->bool{
    ui.add_enabled_ui(enabled,|ui|icon(ui,i,hint,false,size).clicked()).inner
}
fn draw_comp(ui:&mut Ui,v:&Browser,n:usize)->(bool,bool){
    let c=color(ui);
    let entry=n.checked_sub(1).and_then(|i|v.list.rows.get(i));
    let id=entry.and_then(|e|e.draft.id);
    let enabled=(entry.is_some()||v.list.previous)&&v.edit.is_none();
    let (r,_)=ui.allocate_exact_size(vec2(ui.available_width(),50.),Sense::hover());
    let mark=Rect::from_min_max(r.min,pos2(r.left()+38.,r.bottom()));
    let body=Rect::from_min_max(mark.right_top(),r.max);
    let a=ui.interact(mark,ui.make_persistent_id(("comp-apply",n)),Sense::click());
    let b=ui.interact(body,ui.make_persistent_id(("comp-name",n)),Sense::click());
    let app=v.list.active==id&&(id.is_some()||v.list.smart.is_some());
    let selected=v.list.selected==id&&v.edit.is_none();
    let paint=ui.painter();
    let sub=if enabled{c.sub}else{c.sub.gamma_multiply(0.55)};
    let foreground=if enabled{c.text}else{sub};
    if selected{
        paint.rect_filled(r,0.,c.pink);
        paint.rect_filled(Rect::from_min_size(r.min,vec2(3.,r.height())),0.,c.accent);
    }else if enabled&&(a.hovered()||b.hovered()){
        paint.rect_filled(r,0.,c.hover);
    }
    paint.hline(r.x_range(),r.bottom()-0.5,Stroke::new(1.,c.edge));
    if app{glyph(ui,mark,Icon::Check,16.,c.accent);}
    else if n==0{glyph(ui,mark,Icon::RotateCcw,15.,sub);}
    else if a.hovered()&&enabled{glyph(ui,mark,Icon::ArrowRight,16.,c.accent);}
    else{paint.text(mark.center(),Align2::CENTER_CENTER,format!("{n:02}"),egui::FontId::proportional(12.),sub);}
    let mut text=body.shrink2(vec2(3.,0.));
    if let Some(e)=entry{
        if e.missing>0{
            let warning=Rect::from_center_size(pos2(body.right()-13.,body.center().y),vec2(20.,20.));
            glyph(ui,warning,Icon::Info,15.,c.accent);text.max.x-=23.;
        }
        let p=paint.with_clip_rect(text);
        let second=if e.draft.comment.is_empty(){summary(e.draft.flags)}
            else{e.draft.comment.lines().next().unwrap_or_default().to_owned()};
        p.text(text.min+vec2(0.,7.),Align2::LEFT_TOP,&e.draft.name,egui::FontId::proportional(13.5),foreground);
        p.text(text.min+vec2(0.,27.),Align2::LEFT_TOP,second,egui::FontId::proportional(11.5),sub);
    }else{
        paint.with_clip_rect(text).text(text.left_center(),Align2::LEFT_CENTER,previous_name(v.list.smart.is_some()),
            egui::FontId::proportional(13.),sub);
    }
    let choose=enabled&&b.clicked();
    let apply=enabled&&(a.clicked()||crate::widgets::double(&b));
    if enabled{a.on_hover_text("应用此方案");}
    (choose,apply)
}
impl Browser{
    fn index(&self)->Option<usize>{self.list.rows.iter().position(|v|v.draft.id==self.list.selected)}
    fn selected(&self)->Option<&Entry>{self.index().map(|i|&self.list.rows[i])}
    fn apply(&self)->Command{
        if self.list.smart.is_some(){Command::Instance(self.list.selected)}
        else{Command::Apply(self.list.selected)}
    }
    fn show(&mut self,id:Option<i32>){
        if self.list.selected!=id||self.edit.is_some(){
            self.list.selected=id;self.edit=None;self.invalidate();
        }
    }
    fn step(&mut self,forward:bool){
        let n=self.list.rows.len();
        if n==0||self.edit.is_some(){return;}
        let i=self.index();
        let next=if forward{i.map_or(0,|v|(v+1)%n)}else{i.map_or(n-1,|v|(v+n-1)%n)};
        self.show(self.list.rows[next].draft.id);
        self.scroll=true;
    }
    fn side(&mut self,ui:&mut Ui,command:&mut Option<Command>){
        let c=color(ui);
        let count=self.list.rows.len();
        let smart=self.list.smart.is_some();
        let w=ui.available_width();
        let size=if w<209.{26.}else{30.};
        let ready=self.edit.is_none();
        ui.spacing_mut().item_spacing=vec2(2.,0.);
        ui.horizontal(|ui|{
            if w>=228.{
                ui.add_space(8.);
                let (r,_)=ui.allocate_exact_size(vec2(21.,24.),Sense::hover());
                glyph(ui,r,Icon::Layers,17.,c.text);
            }
            ui.add_space(3.);
            ui.label(RichText::new("复合列表").size(13.).strong());
            ui.label(RichText::new(count.to_string()).size(11.).color(c.sub));
            ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
                if tool(ui,Icon::ChevronRight,"下一个图层复合",ready&&count>0,size){self.step(true);}
                if tool(ui,Icon::ChevronLeft,"上一个图层复合",ready&&count>0,size){self.step(false);}
            });
        });
        ui.separator();
        let height=(ui.available_height()-if smart{3.}else{size+14.}).max(54.);
        let mut list=ScrollArea::vertical().id_salt("comps-list").max_height(height).auto_shrink([false,false]);
        if self.scroll{
            self.scroll=false;
            let offset=self.index().map_or(0.,|i|(i+1)as f32*50.-height*0.5);
            list=list.vertical_scroll_offset(offset.max(0.));
        }
        if count==0{
            list.show(ui,|ui|{
                ui.add_space(14.);
                ui.label(RichText::new(if smart{"原稿还没有图层复合。编辑智能对象内容后可在原稿中新建。"}
                    else{"设置图层可见性、位置和外观，保存为第一个复合。"}).color(c.sub).size(13.));
            });
        }else{
            list.show_rows(ui,50.,count+1,|ui,rows|{
                for n in rows{
                    let (select,apply)=draw_comp(ui,self,n);
                    if select||apply{
                        self.show(n.checked_sub(1).map(|i|self.list.rows[i].draft.id).unwrap_or_default());
                        if apply{*command=Some(self.apply());}
                    }
                }
            });
        }
        if smart{return;}
        ui.separator();
        ui.horizontal(|ui|{
            let n=self.index();
            if tool(ui,Icon::Plus,"新建图层复合",ready&&count<model::MAX,size){
                self.edit=Some(Draft::new(count));self.invalidate();
            }
            let valid=ready&&n.is_some();
            if tool(ui,Icon::Copy,"复制图层复合",valid&&count<model::MAX,size){
                *command=self.list.selected.map(Command::Duplicate);
            }
            if tool(ui,Icon::ArrowUp,"上移复合",valid&&n.is_some_and(|i|i>0),size){
                *command=self.list.selected.zip(n).map(|(id,i)|Command::Move(id,i.saturating_sub(1)));
            }
            if tool(ui,Icon::ArrowDown,"下移复合",valid&&n.is_some_and(|i|i+1<count),size){
                *command=self.list.selected.zip(n).map(|(id,i)|Command::Move(id,i+1));
            }
            ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
                if tool(ui,Icon::Trash2,"删除图层复合",valid,size){*command=self.list.selected.map(Command::Remove);}
            });
        });
    }
    fn picture(&self,ui:&mut Ui,height:f32){
        let c=color(ui);
        let (r,_)=ui.allocate_exact_size(vec2(ui.available_width(),height.max(98.)),Sense::hover());
        let p=ui.painter();
        p.rect_filled(r,6.,c.field);
        if let Some(texture)=&self.texture{
            let s=texture.size_vec2();
            let fit=r.shrink(11.);
            let size=s*(fit.width()/s.x).min(fit.height()/s.y);
            let image=Rect::from_center_size(r.center(),size);
            let paint=p.with_clip_rect(image);
            paint.rect_filled(image,0.,C::WHITE);
            let cols=(size.x/9.).ceil() as u32;
            let rows=(size.y/9.).ceil() as u32;
            for y in 0..rows{
                for x in ((y%2)..cols).step_by(2){
                    paint.rect_filled(Rect::from_min_size(image.min+vec2(x as f32*9.,y as f32*9.),vec2(9.,9.)),0.,C::from_gray(225));
                }
            }
            paint.image(texture.id(),image,Rect::from_min_max(pos2(0.,0.),pos2(1.,1.)),C::WHITE);
        }else if let Some(e)=&self.error{
            ui.new_child(UiBuilder::new().max_rect(r.shrink(10.))).add(egui::Label::new(RichText::new(e).color(c.accent)).wrap());
        }else{
            ui.new_child(UiBuilder::new().max_rect(Rect::from_center_size(r.center(),vec2(24.,24.)))).add(egui::Spinner::new());
        }
    }
    fn detail(&mut self,ui:&mut Ui,command:&mut Option<Command>){
        let c=color(ui);
        let smart=self.list.smart.is_some();
        let height=ui.available_height();
        let w=ui.available_width();
        ui.spacing_mut().item_spacing.y=8.;
        ScrollArea::vertical().id_salt("comp-properties").max_height(height).auto_shrink([false,false]).show(ui,|ui|{
            let bottom=if self.edit.is_some(){if w>343.{201.}else{248.}}else{136.};
            self.picture(ui,height-bottom);
            if let Some(draft)=&mut self.edit{
                ui.add(egui::TextEdit::singleline(&mut draft.name).hint_text("复合名称").char_limit(140).desired_width(f32::INFINITY));
                ui.add(egui::TextEdit::multiline(&mut draft.comment).hint_text("注释").char_limit(750)
                    .desired_rows(2).desired_width(f32::INFINITY));
                let columns=if w>343.{2}else{1};
                egui::Grid::new("comp-flags").num_columns(columns).spacing(vec2(9.,5.)).show(ui,|ui|{
                    let f=&mut draft.flags;
                    for (n,(v,label)) in [(&mut f.visibility,"可见性"),(&mut f.position,"位置"),
                        (&mut f.appearance,"外观与图层样式"),(&mut f.objects,"智能对象中的复合")].into_iter().enumerate(){
                        ui.checkbox(v,label);
                        if (n+1)%columns==0{ui.end_row();}
                    }
                });
                ui.label(RichText::new(if draft.id.is_some(){"新勾选的项目将记录当前文档中的值。"}
                    else{"记录当前状态。所有复合共用原始图层和绘画内容。"}).size(12.).color(c.sub));
            }else{
                let mut edit=None;
                if let Some(item)=self.selected(){
                    ui.add(egui::Label::new(RichText::new(&item.draft.name).strong()).truncate());
                    ui.label(RichText::new(summary(item.draft.flags)).color(c.sub).size(12.));
                    if !item.draft.comment.is_empty(){ui.label(&item.draft.comment);}
                    if item.missing>0{
                        ui.label(RichText::new(format!("有 {} 个原图层已移除，应用时将忽略。",item.missing)).color(c.accent));
                    }
                    if !smart{
                        ui.horizontal_wrapped(|ui|{
                            if ui.button("复合选项").clicked(){edit=Some(item.draft.clone());}
                            if ui.button("更新复合").clicked(){*command=Some(Command::Update(item.draft.id,false));}
                            if ui.button("仅更新所选图层").clicked(){*command=Some(Command::Update(item.draft.id,true));}
                        });
                    }
                }else{
                    ui.label(RichText::new(previous_name(smart)).strong());
                    ui.label(RichText::new(if smart{"使用原稿保存时的显示状态。"}else{"切换前的图层显示方案。"}).color(c.sub));
                }
                if let Some(name)=&self.list.smart{
                    ui.label(RichText::new(format!("只更改「{name}」的显示方案，其他副本保持原状。")).size(12.).color(c.sub));
                }
                if edit.is_some(){self.edit=edit;}
            }
        });
    }
}

pub(super) fn show(ctx:&Context,v:&mut Browser,format:&mut Format)->(bool,Option<Command>){
    let smart=v.list.smart.is_some();
    let mut close=false;let mut cmd=None;
    let size=ctx.screen_rect().size();
    let width=(size.x-36.).clamp(231.,780.);
    let compact=width<463.;
    let mut cancel=false;
    let modal=egui::Modal::new("layer-comps-dialog".into()).show(ctx,|ui|{
        ui.set_width(width);
        let c=color(ui);
        ui.horizontal(|ui|{
            let (rect,_)=ui.allocate_exact_size(vec2(13.,24.),Sense::hover());
            widgets::stroke_diamond(ui,rect.center(),5.,c.accent,c.accent);
            ui.label(RichText::new(if smart{"智能对象中的图层复合"}else{"图层复合"}).strong().size(16.));
            if width>=375.{ui.label(RichText::new("LAYER COMPS").size(10.5).color(c.sub));}
            ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
                if icon(ui,Icon::X,"关闭",false,28.).clicked(){close=true;}
            });
        });
        ui.separator();
        if v.edit.is_none(){
            if ui.input(|i|i.key_pressed(Key::ArrowUp)){v.step(false);}
            if ui.input(|i|i.key_pressed(Key::ArrowDown)){v.step(true);}
            if ui.input(|i|i.key_pressed(Key::Enter)){cmd=Some(v.apply());}
        }
        let batch=!smart&&v.edit.is_none()&&!v.list.rows.is_empty();
        let height=(size.y-if compact&&batch{173.}else{134.}).clamp(167.,466.);
        let (body,_)=ui.allocate_exact_size(vec2(width,height),Sense::hover());
        let mut left=body;
        let mut right=body;
        let pad=if width<688.{8.}else{15.};
        if compact{
            left.max.y+=((height*0.4).clamp(127.,179.)-height).min(0.);
            right.min.y=left.bottom()+7.;
            ui.painter().hline(left.x_range(),left.bottom(),Stroke::new(1.,c.edge));
        }else{
            left.max.x=body.left()+(width*0.37).max(165.);
            right.min.x=left.right()+pad;
            ui.painter().vline(left.right(),left.y_range(),Stroke::new(1.,c.edge));
        }
        let show_side=!compact||height>=302.&&v.edit.is_none();
        if show_side{
            ui.painter().rect_filled(left,0.,c.mist);
            ui.scope_builder(UiBuilder::new().max_rect(left.shrink(4.)),|ui|{
                ui.set_clip_rect(ui.clip_rect().intersect(left));v.side(ui,&mut cmd);
            });
        }else{
            right=body;
            if v.edit.is_none(){
                let pick=Rect::from_min_size(body.min,vec2(width,36.));
                right.min.y+=40.;
                ui.scope_builder(UiBuilder::new().max_rect(pick),|ui|{
                    let title=v.selected().map_or_else(||previous_name(smart),|e|e.draft.name.as_str()).to_owned();
                    let mut choice=None;
                    ui.horizontal(|ui|{
                        egui::ComboBox::from_id_salt("compact-comp-choice").width(width-48.).selected_text(title).show_ui(ui,|ui|{
                            if v.list.previous&&ui.selectable_label(v.list.selected.is_none(),previous_name(smart)).clicked(){choice=Some(None);}
                            for item in &v.list.rows{
                                if ui.selectable_label(item.draft.id==v.list.selected,&item.draft.name).clicked(){choice=Some(item.draft.id);}
                            }
                        });
                        if !smart&&icon(ui,Icon::Plus,"新建复合",false,26.).clicked(){
                            v.edit=Some(Draft::new(v.list.rows.len()));v.invalidate();
                        }
                    });
                    if let Some(id)=choice{v.show(id);}
                });
            }
        }
        ui.scope_builder(UiBuilder::new().max_rect(right.shrink(3.)),|ui|{
            ui.set_clip_rect(ui.clip_rect().intersect(right));
            v.detail(ui,&mut cmd);
        });
        ui.separator();
        ui.horizontal_wrapped(|ui|{
            ui.spacing_mut().interact_size.y=31.;
            if batch{
                egui::ComboBox::from_id_salt("comps-format").width(100.).selected_text(format.extension().to_ascii_uppercase())
                    .show_ui(ui,|ui|{
                        for value in [Format::Png,Format::WebP,Format::Jpeg,Format::Psd,Format::Psb]{
                            ui.selectable_value(format,value,value.label());
                        }
                    });
                if ui.button("批量导出").clicked(){cmd=Some(Command::Export);}
            }
            if !compact{ui.add_space((ui.available_width()-204.).max(0.));}
            if let Some(draft)=&v.edit{
                if ui.button("取消").clicked(){cancel=true;}
                let title=if draft.id.is_none(){"新建复合"}else{"保存选项"};
                if active(ui,title,!draft.name.trim().is_empty()&&draft.flags.any()){
                    cmd=Some(Command::Save(draft.clone()));
                }
            }else{
                if ui.button(if smart{"取消"}else{"完成"}).clicked(){close=true;}
                if active(ui,if smart{"应用到此副本"}else{"应用复合"},v.list.selected.is_some()||v.list.previous){
                    cmd=Some(v.apply());
                }
            }
        });
    });
    if cancel||modal.should_close(){
        if v.edit.take().is_some()&&!v.list.rows.is_empty(){v.invalidate();}
        else{close=true;}
    }
    (close,cmd)
}
