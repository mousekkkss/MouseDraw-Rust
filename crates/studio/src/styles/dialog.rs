//! Wide windows use the familiar three columns. A portrait window gives
//! the whole top half to the preview and switches the two editing panes.
use super::*;

#[derive(Clone,Copy,PartialEq,Eq)]
pub(super) enum Tab{List,Options}

fn spacing(ui:&mut Ui,mobile:bool){
    ui.spacing_mut().item_spacing=vec2(6.,if mobile{7.}else{5.});
    ui.spacing_mut().interact_size.y=if mobile{32.}else{25.};
    ui.spacing_mut().button_padding=vec2(8.,4.);
}
fn button(ui:&mut Ui,label:&str,on:bool,height:f32)->bool{
    let c=Chrome::from_visuals(ui.visuals());
    let (area,response)=ui.allocate_exact_size(vec2(ui.available_width().max(20.),height),Sense::click());
    let ink=if on{c.accent}else{c.text};
    if on||response.hovered(){ui.painter().rect_filled(area,4.,if on{c.selected}else{c.hover});}
    ui.painter().text(area.left_center()+vec2(8.,0.),Align2::LEFT_CENTER,label,FontId::proportional(13.),ink);
    response.clicked()
}
fn accessible(ui:&mut Ui,enabled:bool,kind:Icon,label:&str)->bool{
    ui.add_enabled_ui(enabled,|ui|icon(ui,kind,label,false,26.).clicked()).inner
}
fn panel_name(edit:&Edit)->&str{
    if let Some(i)=edit.selected(){edit.draft.style.items[i].kind.name()}
    else if edit.page==Page::Presets{"样式预设"}else{"混合选项"}
}
impl Panel{
    fn active(&mut self,edit:&mut Edit,page:Page){
        if page!=edit.page{self.controls.reset_focus();}
        edit.page=page;self.tab=Tab::Options;self.fold=false;
    }
    fn append(&mut self,edit:&mut Edit,kind:Kind){
        if let Err(e)=edit.insert(self.catalog.book.make_step(kind),0){self.warning=e}
        else{self.controls.reset_focus();self.tab=Tab::Options;}
    }
    fn duplicate(&mut self,edit:&mut Edit){
        if let Some(i)=edit.selected(){
            let p=edit.draft.style.items[i].clone();
            if let Err(e)=edit.insert(p,i){self.warning=e}
            else{self.controls.reset_focus();}
        }
    }
    fn rail(&mut self,ui:&mut Ui,r:Rect,c:Chrome,d:&Desk,edit:&mut Edit){
        ui.painter().rect_filled(r,0.,c.mist);
        let mut rail=section(ui,"effects-list",r.shrink2(vec2(8.,7.)));
        rail.spacing_mut().item_spacing.y=3.;
        let h=if d.android{39.}else{32.};
        if button(&mut rail,"混合选项",edit.page==Page::Blend,h){self.active(edit,Page::Blend)}
        if button(&mut rail,"样式预设",edit.page==Page::Presets,h){self.active(edit,Page::Presets)}
        rail.separator();
        let count=edit.draft.style.items.len();
        rail.horizontal(|ui|{
            ui.spacing_mut().item_spacing.x=6.;
            let s=&mut edit.draft.style;
            if accessible(ui,count>0,if s.enabled{Icon::Eye}else{Icon::EyeOff},"显示或隐藏全部效果"){s.enabled=!s.enabled}
            ui.strong("图层效果");ui.weak(format!("{} / {count}",s.items.iter().filter(|p|p.enabled).count()));
        });
        egui::ScrollArea::vertical().id_salt("fx-list").auto_shrink([false,false]).show(&mut rail,|ui|{
            let mut select=None;
            for (i,p)in edit.draft.style.items.iter_mut().enumerate(){
                let active=edit.page==Page::Item(i);
                let (area,_)=ui.allocate_exact_size(vec2(ui.available_width(),h),Sense::hover());
                let name=Rect::from_min_max(area.left_top()+vec2(26.,0.),area.right_bottom()-vec2(23.,0.));
                let res=ui.interact(name,ui.id().with(("fx-edit",&p.id)),Sense::click());
                let knob=cell(area.right()-22.,area.top(),22.,h);
                let handle=ui.interact(knob,ui.id().with(("fx-sort",&p.id)),Sense::drag()).on_hover_text("拖动调整顺序");
                if active||res.hovered(){ui.painter().rect_filled(area,5.,if active{c.sheet}else{c.hover});}
                let color=if active{c.accent}else if !p.enabled{c.sub}else{c.text};
                ui.painter().text(name.left_center(),Align2::LEFT_CENTER,p.kind.name(),FontId::proportional(13.),color);
                ui.put(cell(area.left()+2.,area.top(),22.,h),egui::Checkbox::without_text(&mut p.enabled));
                if res.clicked(){p.enabled=true;select=Some(i);}
                if count>1{
                    for y in [-4.,0.,4.]{for x in [-2.,2.]{ui.painter().circle_filled(knob.center()+vec2(x,y),1.25,c.sub);}}
                    if handle.drag_started(){self.drag=Some((i,i))}
                    if let Some((from,_))=self.drag&&let Some(pt)=ui.ctx().pointer_interact_pos()&&area.y_range().contains(pt.y){
                        self.drag=Some((from,i));
                        ui.painter().hline(area.x_range(),if i<from{area.top()}else{area.bottom()},Stroke::new(2.,c.accent));
                    }
                }
            }
            if let Some(i)=select{edit.draft.style.enabled=true;self.active(edit,Page::Item(i));}
            if let Some((from,to))=self.drag&&!ui.input(|i|i.pointer.primary_down()){
                self.drag=None;edit.reorder(from,to);
            }
            if count>0{ui.add_space(7.);ui.weak("添加效果");}
            for &kind in Kind::ALL{
                if edit.draft.style.items.iter().any(|p|p.kind==kind){continue}
                if button(ui,&format!("＋  {}",kind.name()),false,h){self.append(edit,kind);}
            }
            if count>0{
                ui.separator();
                if button(ui,"清除全部效果",false,h){edit.draft.style=Style::default();self.active(edit,Page::Blend);}
            }
        });
    }
    fn reset_current(&mut self,edit:&mut Edit){
        if let Some(i)=edit.selected(){
            let p=&mut edit.draft.style.items[i];let id=p.id.clone();
            *p=self.catalog.book.make_step(p.kind);p.id=id;self.controls.reset_focus();
        }else{edit.draft=edit.draft.portion(Part::Effects);}
    }
    fn heading(&mut self,ui:&mut Ui,edit:&mut Edit){
        ui.horizontal_centered(|ui|{
            ui.spacing_mut().item_spacing.x=2.;
            ui.strong(panel_name(edit));
            ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
                if edit.page!=Page::Presets&&icon(ui,Icon::RotateCcw,"重置当前选项",false,26.).clicked(){self.reset_current(edit)}
                if let Some(i)=edit.selected(){
                    let n=edit.draft.style.items.len();
                    if icon(ui,Icon::Trash2,"删除当前效果",false,26.).clicked(){edit.remove();self.controls.reset_focus();}
                    if accessible(ui,n<fx::MAX_EFFECTS,Icon::Copy,"复制此效果  Ctrl+J"){self.duplicate(edit)}
                    if accessible(ui,i+1<n,Icon::ArrowDown,"下移效果"){edit.reorder(i,i+1);}
                    if accessible(ui,i>0,Icon::ArrowUp,"上移效果"){edit.reorder(i,i.saturating_sub(1));}
                }
            });
        });
    }
    fn options(&mut self,ui:&mut Ui,r:Rect,c:Chrome,d:&mut Desk,edit:&mut Edit){
        let head=cell(r.left(),r.top(),r.width(),37.);
        let mut strip=section(ui,"style-heading",head.shrink2(vec2(9.,2.)));
        self.heading(&mut strip,edit);
        ui.painter().hline(head.x_range(),head.bottom(),Stroke::new(1.,c.edge));
        let pane=Rect::from_min_max(head.left_bottom()+vec2(12.,7.),r.right_bottom()-vec2(9.,6.));
        let mut body=section(ui,"style-options",pane);
        spacing(&mut body,d.android);
        if edit.page==Page::Presets{self.compact_library(&mut body,d,edit);return}
        let key=edit.selected().map(|i|edit.draft.style.items[i].id.clone());
        egui::ScrollArea::vertical().auto_shrink([false,false]).id_salt(("style-parameters",&key)).show(&mut body,|ui|{
            ui.set_min_width((pane.width()-16.).max(100.));ui.set_max_width((pane.width()-16.).max(100.));
            if !edit.draft.style.enabled&&ui.button("全部效果已隐藏，点击显示").clicked(){edit.draft.style.enabled=true;}
            if let Some(i)=edit.selected(){
                if !edit.draft.style.items[i].enabled&&ui.button("此效果已关闭，点击启用").clicked(){edit.draft.style.items[i].enabled=true;}
                if let Some(a)=self.controls.effect(ui,d,edit,i,self.light_count){
                    match a{
                        controls::Action::Asset(ramp)=>self.choose(d,Intent::Asset(ramp)),
                        controls::Action::Layer=>self.run(d,Task::Layer),
                        controls::Action::Pattern(p)=>self.run(d,Task::Pattern(p)),
                    }
                }
                ui.separator();
                ui.horizontal_wrapped(|ui|{
                    let item=&edit.draft.style.items[i];let k=item.kind;
                    let active=self.catalog.writable()&&!self.blocked();
                    let save=ui.add_enabled(active,egui::Button::new("设为默认值")).clicked();
                    let clear=ui.add_enabled(active&&self.catalog.book.defaults.contains_key(&k),egui::Button::new("恢复内置默认值")).clicked();
                    if save||clear{
                        let mut book=self.catalog.book.clone();
                        if save{book.defaults.insert(k,item.clone());}else{book.defaults.remove(&k);}
                        self.run(d,Task::Save(book,format!("{}的默认值已更新",k.name())));
                    }
                });
            }else{self.controls.blend(ui,edit);}
            ui.add_space(10.);
        });
    }
    fn layout(&mut self,ui:&mut Ui,r:Rect,c:Chrome,d:&mut Desk,edit:&mut Edit){
        if self.expanded{self.preview.show(ui,r.shrink(8.),c);return}
        let portrait=r.width()<760.||r.height()>r.width();
        if portrait{
            let split=r.height()>364.;
            let mut pane=r;
            if split{
                let split=r.top()+r.height()*0.48;
                let view=Rect::from_min_max(r.left_top(),pos2(r.right(),split));
                pane.min.y=split;
                self.preview.show(ui,view.shrink2(vec2(9.,3.)),c);
                ui.painter().hline(r.x_range(),split,Stroke::new(1.,c.edge));
            }
            let mut tabs=section(ui,"style-tabs",cell(pane.left()+9.,pane.top()+3.,pane.width()-18.,32.));
            tabs.horizontal_centered(|ui|{
                ui.spacing_mut().item_spacing.x=5.;
                ui.selectable_value(&mut self.tab,Tab::List,"图层效果");
                ui.selectable_value(&mut self.tab,Tab::Options,"参数");
                if ui.selectable_label(edit.page==Page::Presets&&self.tab==Tab::Options,"样式预设").clicked(){self.active(edit,Page::Presets);}
                if !split&&ui.button("预览").clicked(){self.expanded=true;}
            });
            pane.min.y+=37.;
            if self.tab==Tab::List{self.rail(ui,pane,c,d,edit)}else{self.options(ui,pane,c,d,edit)}
            return
        }
        let mut left=r.left();
        if !self.fold{
            self.rail(ui,cell(left,r.top(),181.,r.height()),c,d,edit);
            left+=181.;ui.painter().vline(left,r.y_range(),Stroke::new(1.,c.edge));
        }
        let options=((r.right()-left)*0.515).max(305.);
        self.options(ui,cell(left,r.top(),options,r.height()),c,d,edit);
        left+=options;
        ui.painter().vline(left,r.y_range(),Stroke::new(1.,c.edge));
        let right=Rect::from_min_max(pos2(left,r.top()),r.right_bottom());
        ui.painter().rect_filled(right,0.,c.mist);self.preview.show(ui,right.shrink2(vec2(11.,7.)),c);
    }
    fn history_buttons(&mut self,ui:&mut Ui,d:&Desk){
        if accessible(ui,!self.history.past.is_empty(),Icon::Undo2,"撤销样式调整  Ctrl+Z"){self.travel(false,d)}
        if accessible(ui,!self.history.future.is_empty(),Icon::Redo2,"重做样式调整  Ctrl+Y"){self.travel(true,d)}
    }
    fn keys(&mut self,ctx:&Context,d:&Desk,edit:&mut Edit)->bool{
        if ctx.wants_keyboard_input()||self.library||self.blocked()||self.catalog.saving(){return false}
        let key=|k|ctx.input(|i|i.key_pressed(k));let mods=ctx.input(|i|i.modifiers);
        if mods.command||mods.ctrl{
            if key(Key::Z)||key(Key::Y){
                self.travel(key(Key::Y)||mods.shift,d);*edit=self.history.current.clone();
            }else if key(Key::J){self.duplicate(edit);}
            else if let Some(i)=edit.selected(){
                if key(Key::OpenBracket){edit.reorder(i,i+1)}
                if key(Key::CloseBracket){edit.reorder(i,i.saturating_sub(1))}
            }
        }else if key(Key::Delete){edit.remove();self.controls.reset_focus();}
        key(Key::Enter)
    }
    pub(super) fn window(&mut self,d:&mut Desk,ctx:&Context){
        let mut edit=self.history.current.clone();
        let mut apply=self.keys(ctx,d,&mut edit);
        let mut close=false;
        let c=Chrome::from_visuals(&ctx.style().visuals);
        let result=egui::Modal::new("layer-style".into()).frame(egui::Frame::new().fill(c.sheet).corner_radius(9.)).show(ctx,|ui|{
            let screen=ctx.screen_rect().size()-vec2(12.,12.);
            let portrait=screen.x<760.||screen.y>screen.x;
            let target=if self.library{vec2(940.,695.)}else if portrait{vec2(959.,1012.)}else{vec2(1060.,718.)};
            let size=screen.min(target).max(vec2(276.,233.));
            let area=ui.allocate_exact_size(size,Sense::hover()).0;
            let header=cell(area.left(),area.top(),area.width(),42.);
            let foot_height=if self.library&&size.x<579.{79.}else{49.};
            let footer=cell(area.left(),area.bottom()-foot_height,area.width(),foot_height);
            let has_note=!self.notice.is_empty()||!self.warning.is_empty();
            let mut content=Rect::from_min_max(header.left_bottom(),footer.right_top());
            if has_note{content.max.y-=25.;}
            let mut title=section(ui,"style-title",header.shrink2(vec2(13.,2.)));
            title.horizontal_centered(|ui|{
                ui.spacing_mut().item_spacing.x=6.;
                ui.strong(if self.library{"图层样式库"}else if self.group{"图层组样式"}else{"图层样式"});
                if size.x>585.{ui.weak(if self.library{"STYLE LIBRARY"}else if self.group{"组效果按独立合成计算"}else{"Layer style"});}
                ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
                    close=accessible(ui,!self.writing&&self.intent.is_none(),Icon::X,"关闭");
                    if self.task.is_some(){ui.spinner();}
                    if !self.library&&!self.catalog.saving(){
                        if ui.button(if self.expanded{"返回参数"}else{"仅看预览"}).clicked(){self.expanded=!self.expanded;}
                        if !portrait&&!self.expanded&&ui.button(if self.fold{"展开效果栏"}else{"收起效果栏"}).clicked(){self.fold=!self.fold;}
                    }
                });
            });
            ui.painter().hline(header.x_range(),header.bottom(),Stroke::new(1.,c.edge));
            ui.painter().hline(footer.x_range(),footer.top(),Stroke::new(1.,c.edge));
            ui.painter().hline(header.left()+8.0..=header.left()+header.width()*0.21,header.top()+1.,Stroke::new(2.5,c.accent));
            let mut body=section(ui,"style-base",content);
            let mut actions=section(ui,"style-foot",footer.shrink2(vec2(9.,6.)));
            spacing(&mut actions,d.android);
            let disabled=self.blocked();
            if disabled{body.disable();actions.disable();}
            if self.catalog.saving(){
                let box_width=(content.width()-16.).min(393.);
                let center=Rect::from_center_size(content.center(),vec2(box_width,(content.height()-8.).min(265.)));
                let mut pane=section(&mut body,"style-prompt",center);spacing(&mut pane,d.android);
                egui::ScrollArea::vertical().id_salt("style-prompt-scroll").show(&mut pane,|ui|self.prompt(ui,d,&edit));
            }else if self.library{
                let mut pane=section(&mut body,"style-catalog",content.shrink2(vec2(14.,11.)));spacing(&mut pane,d.android);
                self.library_body(&mut pane,d,&mut edit);
                self.library_footer(&mut actions,d,&mut edit);
            }else{
                let snapshot=self.history.current.clone();
                self.layout(&mut body,content,c,d,&mut edit);
                actions.horizontal_centered(|ui|{
                    ui.spacing_mut().item_spacing.x=3.;
                    self.history_buttons(ui,d);
                    if snapshot.draft!=self.history.current.draft||snapshot.link!=self.history.current.link{edit=self.history.current.clone();}
                    if ui.button(if size.x<372.{"新建"}else{"新建样式"}).clicked(){self.catalog.new_draft(d.editor.doc().active_layer());}
                    if size.x>441.&&ui.button("恢复初始").clicked(){edit=self.history.start.clone();self.controls.reset_focus();}
                    ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
                        let t=egui::RichText::new(if size.x<411.{"应用"}else{"应用样式"}).color(c.accent).strong();
                        apply|=ui.add_enabled(self.stamp.is_some(),egui::Button::new(t).fill(c.pink).min_size(vec2(58.,31.))).clicked();
                        close|=ui.button("取消").clicked();
                    });
                });
            }
            if has_note{
                let warning=!self.warning.is_empty();
                let msg=if warning{&self.warning}else{&self.notice};
                let mut line=section(ui,"style-note",cell(area.left()+11.,content.bottom(),area.width()-22.,24.));
                line.add(egui::Label::new(egui::RichText::new(msg).color(if warning{c.accent}else{c.sub})).truncate()).on_hover_text(msg);
            }
        });
        if close||result.should_close(){self.escape();return}
        let dragging=ctx.input(|i|i.pointer.primary_down()).then(||egui::Id::new(("style-edit",edit.selected())));
        self.changed(d,edit,dragging);
        if apply&&!self.blocked()&&!self.library&&!self.catalog.saving(){self.run(d,Task::Apply);}
    }
}
