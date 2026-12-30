use super::*;
use egui::{Align,Layout,ScrollArea,Sense,Stroke,StrokeKind};
use widgets::{color,icon};

fn primary(ui:&mut Ui,text:&str,enabled:bool)->bool{
    ui.add_enabled(enabled,egui::Button::new(RichText::new(text).color(C::WHITE))
        .fill(C::from_rgb(170,26,43)).corner_radius(3.).min_size(vec2(88.,32.))).clicked()
}
fn section(ui:&mut Ui,title:&str){
    let c=color(ui);
    ui.horizontal(|ui|{
        let (r,_)=ui.allocate_exact_size(vec2(12.,14.),Sense::hover());
        widgets::stroke_diamond(ui,r.center(),4.5,c.accent,c.accent);
        ui.label(RichText::new(title).size(14.).strong());
        ui.separator();
    });
}
fn compact(ui:&mut Ui,title:&str,width:f32,active:bool,quiet:bool)->egui::Response{
    let c=color(ui);
    let text=RichText::new(title).size(13.).color(if quiet{c.sub.gamma_multiply(0.70)}else{c.text});
    let b=egui::Button::new(text).truncate().frame(false);
    let response=ui.add_sized(vec2(width.max(38.),29.),b);
    if active{
        ui.painter().vline(response.rect.left(),response.rect.y_range(),Stroke::new(3.,c.accent));
    }
    response.on_hover_text(title)
}
fn marker(ui:&mut Ui,side:f32,active:bool)->bool{
    if active{return icon(ui,Icon::Brush,"恢复来源",true,side).clicked();}
    let (r,response)=ui.allocate_exact_size(vec2(side,side),Sense::click());
    let c=color(ui);
    if response.hovered(){
        crate::dock::chrome::glyph(ui,r,Icon::Brush,17.,c.accent);
    }else{
        let area=Rect::from_center_size(r.center(),vec2(14.,14.));
        ui.painter().rect(area,3.,c.field,Stroke::new(1.,c.edge),StrokeKind::Inside);
    }
    response.on_hover_text("设为历史记录画笔来源").clicked()
}
fn menu(ui:&mut Ui,target:Origin,first:bool,result:&mut Option<Action>){
    let mut choose=|ui:&mut Ui,name:&str,action:Action|{
        if ui.button(name).clicked(){*result=Some(action);ui.close_menu();}
    };
    match target{
        Origin::Revision(rev)=>{
            choose(ui,"设为画笔来源",Action::Use(target,Read::Select(false)));
            choose(ui,"以当时的活动图层为来源",Action::Use(target,Read::Select(true)));
            ui.separator();
            choose(ui,"由此状态新建快照…",Action::New(target,true));
            choose(ui,"由此状态新建工程…",Action::NewProject(target));
            if !first{ui.separator();choose(ui,"删除状态…",Action::Delete(rev));}
        }
        Origin::Snapshot(id)=>{
            choose(ui,"还原快照",Action::Use(target,Read::Restore));
            choose(ui,"设为画笔来源",Action::Use(target,Read::Select(false)));
            choose(ui,"由此快照新建工程…",Action::NewProject(target));
            ui.separator();
            choose(ui,"重命名快照…",Action::Rename(id));
            choose(ui,"移除快照…",Action::Remove(id));
        }
    }
}
fn thumb(ui:&mut Ui,s:&mut Snapshot){
    let (r,_)=ui.allocate_exact_size(vec2(47.,37.),Sense::hover());
    if !ui.is_rect_visible(r){return;}
    let texture=s.texture.get_or_insert_with(||ui.ctx().load_texture(
        format!("snapshot-{}",s.id),s.image.clone(),egui::TextureOptions::LINEAR));
    ui.painter().rect_filled(r,3.,color(ui).field);
    let size=texture.size_vec2()*0.5;
    ui.painter().image(texture.id(),Rect::from_center_size(r.center(),size),
        Rect::from_min_max(Pos2::ZERO,egui::pos2(1.,1.)),C::WHITE);
}
fn options(ui:&mut Ui,p:&mut Preferences,art:bool){
    ui.horizontal(|ui|{
        ui.label("混合");
        egui::ComboBox::from_id_salt("history-mode").width(115.).selected_text(p.blend.name()).show_ui(ui,|ui|{
            for &mode in Blend::ALL{ui.selectable_value(&mut p.blend,mode,mode.name());}
        });
    });
    if art{
        ui.horizontal(|ui|{
            ui.label("笔触");
            egui::ComboBox::from_id_salt("history-art").width(115.).selected_text(p.art.label()).show_ui(ui,|ui|{
                for style in ArtStyle::ALL{ui.selectable_value(&mut p.art,style,style.label());}
            });
        });
        ui.add(egui::Slider::new(&mut p.area,0..=100).text("区域"));
        ui.add(egui::Slider::new(&mut p.tolerance,0..=100).text("容差").suffix("%"));
    }
}
fn panel(ui:&mut Ui,d:&Desk,b:&mut Book,p:&mut Preferences)->Option<Action>{
    let c=color(ui);
    let mut action=None;
    let side=if d.android{36.}else{29.};
    let n=d.editor.history_len();
    let cursor=d.editor.history_cursor();
    let current=Origin::current(d);
    let owned=b.source.as_ref().map(|s|s.origin);
    ui.spacing_mut().item_spacing=vec2(3.,3.);
    ui.horizontal(|ui|{
        if icon(ui,if b.collapsed{Icon::ChevronRight}else{Icon::ChevronDown},"展开或折叠快照",false,side).clicked(){b.collapsed=!b.collapsed;}
        ui.label(RichText::new(format!("快照  {}",b.items.len())).strong());
        ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
            ui.menu_button("•••",|ui|{
                if ui.button("新建快照…").clicked(){action=Some(Action::New(current,true));ui.close_menu();}
                if ui.button("历史记录选项…").clicked(){action=Some(Action::Options);ui.close_menu();}
                ui.separator();
                if ui.button("清除撤销和重做…").clicked(){action=Some(Action::Purge(false));ui.close_menu();}
                if ui.button("清除全部历史和快照…").clicked(){action=Some(Action::Purge(true));ui.close_menu();}
            });
            ui.label(RichText::new(format!("{:.1} MiB",b.used() as f64/MIB as f64)).size(11.).color(c.sub));
        });
    });
    if !b.collapsed&&!b.items.is_empty(){
        ScrollArea::vertical().id_salt("snapshots").max_height((ui.available_height()*0.32).clamp(55.,200.))
            .auto_shrink([false,true]).show_rows(ui,51.,b.items.len(),|ui,range|{
            for index in range{
                let s=&mut b.items[index];
                let target=Origin::Snapshot(s.id);
                ui.push_id(("snap",s.id),|ui|{
                    ui.horizontal(|ui|{
                        if marker(ui,side,owned==Some(target)){action=Some(Action::Use(target,Read::Select(false)));}
                        thumb(ui,s);
                        let w=ui.available_width()-side-3.;
                        let inner=ui.allocate_ui_with_layout(vec2(w.max(64.),49.),Layout::top_down(Align::Min),|ui|{
                            let click=compact(ui,&s.title,w,false,false);
                            if click.clicked(){
                                action=Some(Action::Use(target,if ui.input(|i|i.modifiers.alt){Read::Select(false)}else{Read::Restore}));
                            }
                            click.context_menu(|ui|menu(ui,target,false,&mut action));
                            ui.add(egui::Label::new(RichText::new(format!("{} · {}×{}",s.kind.name(),s.size[0],s.size[1])).size(11.).color(c.sub)).truncate());
                        });
                        inner.response.on_hover_text("还原这份快照");
                        ui.menu_button("⋯",|ui|menu(ui,target,false,&mut action));
                    });
                });
            }
        });
    }
    ui.separator();
    ui.horizontal(|ui|{
        let (r,_)=ui.allocate_exact_size(vec2(18.,22.),Sense::hover());
        crate::dock::chrome::glyph(ui,r,Icon::Brush,15.,c.sub);
        if let Some(src)=&b.source{
            let ready=src.ink.size==d.editor.doc().dimensions();
            let name=if ready{src.title.clone()}else{format!("{} · 尺寸不匹配",src.title)};
            ui.add_sized(vec2((ui.available_width()-side-4.).max(64.),24.),
                egui::Label::new(RichText::new(name).color(if ready{c.sub}else{c.accent})).truncate());
            if icon(ui,Icon::Trash2,"释放历史画笔来源",false,side).clicked(){action=Some(Action::Release);}
        }else{
            ui.label(RichText::new("点左栏笔尖指定恢复来源").size(12.).color(c.sub));
        }
    });
    ui.horizontal_wrapped(|ui|{
        if ui.selectable_label(d.input.extra==Some(385),"恢复画笔").clicked(){action=Some(Action::Choose(false));}
        if ui.selectable_label(d.input.extra==Some(386),"艺术画笔").clicked(){action=Some(Action::Choose(true));}
        ui.menu_button("填充",|ui|{
            if ui.button("从历史记录填充").clicked(){action=Some(Action::Fill(false));ui.close_menu();}
            if ui.button("保留透明度").clicked(){action=Some(Action::Fill(true));ui.close_menu();}
        });
    });
    if matches!(d.input.extra,Some(385|386)){
        egui::CollapsingHeader::new("画笔选项").default_open(d.input.extra==Some(386))
            .show(ui,|ui|options(ui,p,d.input.extra==Some(386)));
    }
    ui.separator();
    let h=if d.android{42.}else{34.};
    let height=(ui.available_height()-side-15.).max(h*2.);
    let mut list=ScrollArea::vertical().id_salt("history-list").max_height(height)
        .min_scrolled_height(h*2.).auto_shrink([false,false]);
    if b.scroll!=Some(d.editor.revision()){
        b.scroll=Some(d.editor.revision());
        list=list.vertical_scroll_offset(((cursor+1) as f32*(h+3.)-height*0.88).max(0.));
    }
    list.show_rows(ui,h,n,|ui,range|{
        for i in range{
            let Some(point)=d.editor.history_point(i)else{continue;};
            let target=Origin::Revision(point.revision);
            ui.push_id(("revision",point.revision),|ui|{
                let (r,_)=ui.allocate_exact_size(vec2(ui.available_width(),h),Sense::hover());
                if i==cursor{ui.painter().rect_filled(r,2.,c.pink);}
                ui.painter().hline(r.x_range(),r.bottom(),Stroke::new(1.,c.edge));
                ui.scope_builder(egui::UiBuilder::new().max_rect(r).layout(Layout::left_to_right(Align::Center)),|ui|{
                    if marker(ui,side,owned==Some(target)){action=Some(Action::Use(target,Read::Select(false)));}
                    let label=format!("{i:02}  {}{}",point.label,if point.parked{"  · 暂存"}else{""});
                    let width=ui.available_width()-side-5.;
                    let click=compact(ui,&label,width,i==cursor,i>cursor);
                    if click.clicked(){
                        action=Some(if ui.input(|i|i.modifiers.alt){Action::Use(target,Read::Select(false))}else{Action::Jump(point.revision)});
                    }
                    click.context_menu(|ui|menu(ui,target,i==0,&mut action));
                    ui.menu_button("⋯",|ui|menu(ui,target,i==0,&mut action));
                });
            });
        }
    });
    ui.separator();
    ui.horizontal(|ui|{
        ui.label(RichText::new(format!("{cursor} / {}\n{:.1} MiB",n-1,d.editor.history_bytes() as f64/MIB as f64)).size(11.).color(c.sub));
        ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
            ui.add_enabled_ui(cursor>0,|ui|{
                if icon(ui,Icon::Trash2,"删除当前状态",false,side).clicked(){action=Some(Action::Delete(d.editor.revision()));}
            });
            if icon(ui,Icon::Camera,"新建快照 · Alt 反转询问方式",false,side).clicked(){
                action=Some(Action::New(current,p.ask^ui.input(|i|i.modifiers.alt)));
            }
            if icon(ui,Icon::CopyPlus,"由当前状态新建工程",false,side).clicked(){action=Some(Action::NewProject(current));}
            if icon(ui,Icon::Settings2,"历史记录选项",false,side).clicked(){action=Some(Action::Options);}
        });
    });
    action
}

fn field(ui:&mut Ui,name:&mut String){
    ui.label("名称");
    let res=ui.add(egui::TextEdit::singleline(name).desired_width(f32::INFINITY).char_limit(140));
    if res.gained_focus(){ui.scroll_to_cursor(Some(Align::Center));}
}
fn dialog(ctx:&Context,form:&mut Dialog,pad:bool)->(bool,Option<Action>){
    let mut cancel=false;let mut accept=false;
    let response=egui::Modal::new("history-dialog".into()).show(ctx,|ui|{
        ui.set_width((ctx.screen_rect().width()-52.).clamp(185.,388.));
        let (title,ok)=match &*form{
            Dialog::Capture(..)=>("新建快照","确定"),
            Dialog::Options(..)=>("历史记录选项","确定"),
            Dialog::Duplicate(..)=>("由历史状态新建工程","新建"),
            Dialog::Rename(..)=>("重命名快照","确定"),
            Dialog::Confirm(title,_,_)=>(title.as_str(),"确认"),
        };
        section(ui,title);
        ScrollArea::vertical().max_height((ctx.screen_rect().height()-152.).max(80.)).show(ui,|ui|{
            ui.spacing_mut().item_spacing.y=9.;
            match form{
                Dialog::Capture(_,name,kind)=>{
                    field(ui,name);
                    ui.separator();ui.label("保存范围");
                    for value in [Kind::Full,Kind::Merged,Kind::Layer]{ui.radio_value(kind,value,value.name());}
                    ui.small("快照保留到工程关闭。需要长期保存时可由快照新建工程。");
                }
                Dialog::Options(p,steps)=>{
                    ui.horizontal(|ui|{ui.label("历史步骤上限");ui.add(egui::DragValue::new(steps).range(1..=2048));});
                    ui.horizontal(|ui|{
                        ui.label("撤销内存上限");
                        ui.add(egui::DragValue::new(&mut p.hot).range(16..=if pad{512}else{4096}).suffix(" MiB"));
                    });
                    ui.horizontal(|ui|{
                        ui.label("快照内存上限");
                        ui.add(egui::DragValue::new(&mut p.snapshots).range(16..=if pad{192}else{768}).suffix(" MiB"));
                    });
                    ui.small("历史记录还受资源设置中的总内存与暂存磁盘限制。缩小步骤上限时可能移除较早的记录。");
                    ui.separator();
                    ui.checkbox(&mut p.initial,"打开工程时建立第一个快照");
                    ui.checkbox(&mut p.manual,"手动保存工程时建立快照");
                    ui.checkbox(&mut p.ask,"新建快照时总是询问");
                    ui.checkbox(&mut p.nonlinear,"允许非线性历史记录");
                    ui.small(if p.nonlinear{"回到较早状态继续绘制时，原来的后续步骤也会保留。"}
                        else{"回到较早状态继续绘制时，原来的后续步骤会被清除。"});
                }
                Dialog::Duplicate(_,name)=>{
                    field(ui,name);
                    ui.small("当前工程保持打开，所选状态将成为独立的 MDS 工程。");
                }
                Dialog::Rename(_,name)=>field(ui,name),
                Dialog::Confirm(_,text,_)=>{ui.label(text.as_str());}
            }
        });
        let valid=match &*form{
            Dialog::Capture(_,name,_)|Dialog::Rename(_,name)|Dialog::Duplicate(_,name)=>!name.trim().is_empty(),
            _=>true,
        };
        ui.separator();
        ui.horizontal(|ui|{
            cancel=ui.button("取消").clicked();
            ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
                accept=primary(ui,ok,valid)||(valid&&ui.input(|i|i.key_pressed(egui::Key::Enter)));
            });
        });
    });
    if cancel||response.should_close(){return (false,None);}
    if !accept{return (true,None);}
    let action=match form{
        Dialog::Capture(origin,name,kind)=>Action::Use(*origin,Read::Capture(name.trim().into(),*kind)),
        Dialog::Duplicate(origin,name)=>Action::Use(*origin,Read::Duplicate(name.trim().into())),
        Dialog::Rename(id,name)=>Action::Title(*id,name.trim().into()),
        Dialog::Options(p,steps)=>Action::Apply(p.clone(),*steps),
        Dialog::Confirm(_,_,action)=>std::mem::replace(action,Action::Release),
    };
    (false,Some(action))
}
impl Desk{
    fn history_contents(&mut self, ui: &mut Ui, h:&mut HistoryTools)->Option<Action>{
        let mut action=None;
        if self.selections.painting(){
            ui.label("临时蒙版或通道有独立历史。");
            ui.horizontal(|ui|{
                if icon(ui,Icon::Undo2,"撤销",false,31.).clicked(){self.step_history(false);}
                if icon(ui,Icon::Redo2,"重做",false,31.).clicked(){self.step_history(true);}
            });
        }else{
            let b=h.books.entry(h.current).or_default();
            action=panel(ui,self,b,&mut h.prefs);
        }
        action
    }

    pub(crate) fn history_palette(&mut self,ui:&mut Ui){
        if self.history_tools.modal(){return;}
        let mut h=std::mem::take(&mut self.history_tools);
        h.sync(self);
        let action=self.history_contents(ui,&mut h);
        let save=matches!(action,Some(Action::Apply(..)));
        if let Some(a)=action&&let Err(e)=h.action(self,a){h.problem=Some(e);}
        self.history_tools=h;
        if save{self.save_preferences(false);}
    }

    pub fn history_ui(&mut self,ctx:&Context){
        if self.side_docked()&&!self.history_tools.modal(){return;}
        if self.gallery.open||!self.history_open&&!self.history_tools.modal(){return;}
        let mut h=std::mem::take(&mut self.history_tools);
        h.sync(self);
        let mut action=None;
        if let Some(text)=&h.problem{
            let mut close=false;
            let response=egui::Modal::new("history-alert".into()).show(ctx,|ui|{
                ui.set_width((ctx.screen_rect().width()-54.).clamp(174.,384.));
                section(ui,if h.comps.open(){"图层复合"}else{"历史记录"});ui.label(text);
                if ui.button("知道了").clicked(){close=true;}
            });
            if close||response.should_close(){h.problem=None;}
        }else if let Some(work)=&h.pending{
            egui::Modal::new("history-wait".into()).show(ctx,|ui|{
                ui.horizontal_wrapped(|ui|{
                    ui.spinner();ui.label(work.label);
                    if let Some((n,total))=&h.comps.progress{
                        ui.label(format!("{} / {total}",n.load(std::sync::atomic::Ordering::Relaxed)));
                    }
                    if ui.button("取消").clicked(){work.task.cancel();}
                });
            });
        }else if let Some(mut pop)=h.dialog.take(){
            let (keep,next)=dialog(ctx,&mut pop,self.android);
            if keep{h.dialog=Some(pop);}
            action=next;
        }else if h.comps.open(){
            if let Err(e)=h.comp_ui(self,ctx){h.problem=Some(e);}
        }else if self.history_open{
            let mut open=true;
            let title=if h.prefs.nonlinear{"非线性历史"}else{"历史记录"};
            let height=(ctx.screen_rect().height()-128.).clamp(248.,528.);
            let width=(ctx.screen_rect().width()-42.).clamp(214.,302.);
            egui::Window::new(title).id("history-board".into()).open(&mut open)
                .default_size(vec2(width,height)).min_width(width.min(251.)).min_height(248.).show(ctx,|ui|{
                    action=self.history_contents(ui,&mut h);
                });
            self.history_open=open;
        }
        let save=matches!(action,Some(Action::Apply(..)));
        if let Some(a)=action&&let Err(e)=h.action(self,a){h.problem=Some(e);}
        self.history_tools=h;
        if save{self.save_preferences(false);}
    }
}
