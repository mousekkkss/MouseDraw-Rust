//! Wide windows use the familiar three columns. A portrait window gives
//! the whole top half to the preview and switches the two editing panes.
use super::*;

#[derive(Clone,Copy,PartialEq,Eq)]
pub(super) enum Tab{List,Options}

use crate::{workbench,dock::chrome::glyph};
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
        let mut rail=section(ui,"effects-list",r.shrink2(vec2(6.,5.)));
        let h=if r.height()<290.{34.}else if r.width()<=171.{46.}else{48.};
        rail.spacing_mut().item_spacing.y=2.;
        if chrome::rail_button(&mut rail,"混合选项",Icon::SlidersHorizontal,edit.page==Page::Blend,h,true){self.active(edit,Page::Blend)}
        if chrome::rail_button(&mut rail,"样式预设",Icon::Grid2X2,edit.page==Page::Presets,h,true){self.active(edit,Page::Presets)}
        let count=edit.draft.style.items.len();
        rail.add_space(3.);
        let (bar,_)=rail.allocate_exact_size(vec2(rail.available_width(),h),Sense::hover());
        rail.painter().hline(r.x_range(),bar.top(),Stroke::new(1.,c.edge));
        let s=&mut edit.draft.style;
        let toggle=rail.interact(bar,rail.id().with("effects-toggle"),Sense::click()).on_hover_text("显示或隐藏全部效果");
        if toggle.clicked()&&count>0{s.enabled=!s.enabled;}
        let pen=rail.painter();
        glyph(&rail,cell(bar.left(),bar.top(),42.,h),if s.enabled{Icon::Eye}else{Icon::EyeOff},15.,if toggle.hovered(){c.accent}else{c.sub});
        pen.text(bar.left_center()+vec2(49.,0.),Align2::LEFT_CENTER,"图层效果",FontId::proportional(12.),c.sub);
        pen.text(bar.right_center()-vec2(3.,0.),Align2::RIGHT_CENTER,format!("{} / {count}",s.items.iter().filter(|p|p.enabled).count()),FontId::proportional(12.),c.sub);
        rail.spacing_mut().item_spacing.y=0.;
        egui::ScrollArea::vertical().id_salt("fx-list").auto_shrink([false,false]).show(&mut rail,|ui|{
            let mut select=None;
            for (i,p)in edit.draft.style.items.iter_mut().enumerate(){
                let active=edit.page==Page::Item(i);
                let (area,_)=ui.allocate_exact_size(vec2(ui.available_width(),h),Sense::hover());
                let mut side:f32=if area.width()<161.{37.}else{46.};
                if d.android{side=side.max(42.);}
                let name=Rect::from_min_max(area.left_top()+vec2(side,0.),area.right_bottom()-vec2(if count>1{side}else{4.},0.));
                let res=ui.interact(name,ui.id().with(("fx-edit",&p.id)),Sense::click());
                let left=cell(area.left(),area.top(),side,h);
                let toggle=ui.interact(left,ui.id().with(("fx-switch",&p.id)),Sense::click()).on_hover_text("启用或关闭此效果");
                if toggle.clicked(){p.enabled=!p.enabled;}
                if active||res.hovered()||toggle.hovered(){ui.painter().rect_filled(area,7.,if active{c.sheet}else{c.hover});}
                if active{ui.painter().vline(area.left()+1.,area.top()+h*0.23..=area.bottom()-h*0.23,Stroke::new(2.,c.accent));}
                chrome::mark(ui,c,Rect::from_center_size(left.center(),Vec2::splat(19.)),p.enabled);
                let color=if active{c.accent}else if !p.enabled{c.sub}else{c.text};
                let font=if name.width()<75.{11.75}else{13.};
                ui.painter_at(name).text(name.left_center(),Align2::LEFT_CENTER,p.kind.name(),FontId::proportional(font),color);
                if active{ui.painter_at(name).text(name.left_center()+vec2(0.45,0.),Align2::LEFT_CENTER,p.kind.name(),FontId::proportional(font),color.gamma_multiply(0.55));}
                if res.clicked(){p.enabled=true;select=Some(i);}
                if count>1{
                    let knob=cell(area.right()-side,area.top(),side,h);
                    let handle=ui.interact(knob,ui.id().with(("fx-sort",&p.id)),Sense::drag()).on_hover_text("拖动调整顺序");
                    for y in [-5.,0.,5.]{for x in [-2.,2.]{ui.painter().circle_filled(knob.center()+vec2(x,y),1.3,if handle.hovered(){c.accent}else{c.grip});}}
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
            if count>0{
                ui.add_space(8.);
                let (line,_)=ui.allocate_exact_size(vec2(ui.available_width(),35.),Sense::hover());
                ui.painter().hline(line.x_range(),line.top(),Stroke::new(1.,c.edge));
                ui.painter().text(line.left_center()+vec2(10.,0.),Align2::LEFT_CENTER,"添加效果",FontId::proportional(11.5),c.sub);
            }
            for &kind in Kind::ALL{
                if edit.draft.style.items.iter().any(|p|p.kind==kind){continue}
                if chrome::rail_button(ui,kind.name(),Icon::Plus,false,h,false){self.append(edit,kind);}
            }
            if count>0{
                ui.separator();
                if chrome::rail_button(ui,"清除全部效果",Icon::Trash2,false,h,false){edit.draft.style=Style::default();self.active(edit,Page::Blend);}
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
        let c=Chrome::from_visuals(ui.visuals());
        let width=ui.available_width();
        let h=if width<252.{27.}else if width<304.{32.}else if width<352.{39.}else{46.};
        ui.horizontal_centered(|ui|{
            ui.spacing_mut().item_spacing.x=1.;
            let text=panel_name(edit);
            let label=FontId::proportional(if width<280.{12.}else{13.5});
            let (r,_)=ui.allocate_exact_size(vec2((width-h*5.-16.).clamp(53.,154.),h),Sense::hover());
            ui.painter_at(r).text(r.left_center(),Align2::LEFT_CENTER,text,label.clone(),c.text);
            ui.painter_at(r).text(r.left_center()+vec2(0.45,0.),Align2::LEFT_CENTER,text,label,c.text.gamma_multiply(0.55));
            ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
                if edit.page!=Page::Presets&&chrome::tool(ui,Icon::RotateCcw,"重置当前选项",h,false,true){self.reset_current(edit)}
                if let Some(i)=edit.selected(){
                    let n=edit.draft.style.items.len();
                    if chrome::tool(ui,Icon::Trash2,"删除当前效果",h,false,true){edit.remove();self.controls.reset_focus();}
                    chrome::rule(ui,24.);
                    if chrome::tool(ui,Icon::CopyPlus,"复制此效果  Ctrl+J",h,false,n<fx::MAX_EFFECTS){self.duplicate(edit)}
                    if chrome::tool(ui,Icon::ArrowDown,"下移效果",h,false,i+1<n){edit.reorder(i,i+1);}
                    if chrome::tool(ui,Icon::ArrowUp,"上移效果",h,false,i>0){edit.reorder(i,i.saturating_sub(1));}
                }
            });
        });
    }
    fn options(&mut self,ui:&mut Ui,r:Rect,c:Chrome,d:&mut Desk,edit:&mut Edit){
        ui.painter().rect_filled(r,0.,c.sheet);
        let head=cell(r.left(),r.top(),r.width(),if r.height()<312.{43.}else{56.});
        let mut strip=section(ui,"style-heading",head.shrink2(vec2(if r.width()<350.{10.}else{16.},2.)));
        self.heading(&mut strip,edit);
        ui.painter().hline(head.x_range(),head.bottom(),Stroke::new(1.,c.edge));
        let inset=if r.width()>=356.{16.}else{10.};
        let pane=Rect::from_min_max(head.left_bottom()+vec2(inset,0.),r.right_bottom()-vec2(4.,0.));
        let mut body=section(ui,"style-options",pane);
        chrome::skin(&mut body,d.android);
        if edit.page==Page::Presets{
            let mut contents=section(&mut body,"style-preview-shelf",Rect::from_min_max(pane.left_top()+vec2(0.,10.),pane.right_bottom()));
            chrome::skin(&mut contents,d.android);self.compact_library(&mut contents,d,edit);return
        }
        let key=edit.selected().map(|i|edit.draft.style.items[i].id.clone());
        egui::ScrollArea::vertical().auto_shrink([false,false]).id_salt(("style-parameters",&key)).show(&mut body,|ui|{
            ui.add_space(12.);
            let active=(pane.width()-inset).max(128.);ui.set_min_width(active);ui.set_max_width(active);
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
                    let size=vec2((ui.available_width()-9.)*0.5,45.);
                    let save=ui.add_enabled(active,egui::Button::new("设为默认值").min_size(size)).clicked();
                    let clear=ui.add_enabled(active&&self.catalog.book.defaults.contains_key(&k),egui::Button::new("恢复内置默认值").min_size(size)).clicked();
                    if save||clear{
                        let mut book=self.catalog.book.clone();
                        if save{book.defaults.insert(k,item.clone());}else{book.defaults.remove(&k);}
                        self.run(d,Task::Save(book,format!("{}的默认值已更新",k.name())));
                    }
                });
            }else{self.controls.blend(ui,edit);}
            ui.add_space(18.);
        });
    }
    fn layout(&mut self,ui:&mut Ui,r:Rect,c:Chrome,d:&mut Desk,edit:&mut Edit){
        let wide=d.editor.doc().depth==canvas::Depth::Sixteen;
        if self.expanded{self.preview.show(ui,r.shrink2(vec2(12.,0.)),c,wide);return}
        let portrait=r.width()<732.||r.height()>r.width();
        if portrait{
            let split=r.height()>369.;
            let mut pane=r;
            if split{
                let split=r.top()+r.height()*0.48;
                let view=Rect::from_min_max(r.left_top(),pos2(r.right(),split));
                pane.min.y=split;
                self.preview.show(ui,view.shrink2(vec2(10.,0.)),c,wide);
                ui.painter().hline(r.x_range(),split,Stroke::new(1.,c.edge));
            }
            let active=if self.tab==Tab::List{0}else if edit.page==Page::Presets{2}else{1};
            let h=if pane.height()<267.{36.}else{48.};
            let names:&[&str]=if split{&["图层效果","参数","样式预设"]}else{&["图层效果","参数","样式预设","预览"]};
            let next=workbench::tabs(ui,cell(pane.left()+8.,pane.top()+3.,pane.width()-16.,h),names,active);
            if active!=next{match next{
                0=>self.tab=Tab::List,
                1=>{if edit.page==Page::Presets{self.active(edit,Page::Blend);}else{self.tab=Tab::Options;}}
                2=>self.active(edit,Page::Presets),
                _=>self.expanded=true,
            }}
            pane.min.y+=h+6.;
            if self.tab==Tab::List{self.rail(ui,pane,c,d,edit)}else{self.options(ui,pane,c,d,edit)}
            return
        }
        let chrome::Columns{rail,options,padding}=chrome::Columns::fit(r.width(),self.fold);
        let mut left=r.left();
        if !self.fold{
            self.rail(ui,cell(left,r.top(),rail,r.height()),c,d,edit);
            left+=rail;
        }
        self.options(ui,cell(left,r.top(),options,r.height()),c,d,edit);
        if !self.fold{ui.painter().vline(left,r.y_range(),Stroke::new(1.,c.edge));}
        left+=options;
        ui.painter().vline(left,r.y_range(),Stroke::new(1.,c.edge));
        let right=Rect::from_min_max(pos2(left,r.top()),r.right_bottom());
        self.preview.show(ui,right.shrink2(vec2(padding,0.)),c,wide);
    }
    fn history_buttons(&mut self,ui:&mut Ui,d:&Desk){
        let side=if ui.available_width()<470.{31.}else{45.};
        if chrome::tool(ui,Icon::Undo2,"撤销样式调整  Ctrl+Z",side,false,!self.history.past.is_empty()){self.travel(false,d)}
        if chrome::tool(ui,Icon::Redo2,"重做样式调整  Ctrl+Y",side,false,!self.history.future.is_empty()){self.travel(true,d)}
        chrome::rule(ui,side);
    }
    fn keys(&mut self,ctx:&Context,d:&Desk,edit:&mut Edit)->bool{
        if ctx.wants_keyboard_input()||self.controls.focus_curve(ctx)||self.library||self.blocked()||self.catalog.saving(){return false}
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
        let result=egui::Modal::new("layer-style".into()).frame(workbench::surface(c)).show(ctx,|ui|{
            workbench::skin(ui);
            let viewport=ctx.screen_rect().size();
            let portrait=viewport.x<760.||viewport.y>viewport.x;
            let margin=if viewport.x<560.||viewport.y<380.{vec2(8.,8.)}else if viewport.x<921.{vec2(20.,22.)}else{vec2(32.,32.)};
            let target=if self.library{vec2(956.,695.)}else if portrait{vec2(959.,1056.)}else{vec2(1060.,718.)};
            let size=(viewport-margin).min(target).max(vec2(276.,233.));
            let area=ui.allocate_exact_size(size,Sense::hover()).0;
            let h=if size.y<372.{42.}else if size.x<890.{52.}else if self.library{57.}else{58.};
            let header=cell(area.left(),area.top(),area.width(),h);
            let foot_height=if self.library&&size.x<579.{if size.x<416.{114.}else{88.}}else{h};
            let footer=cell(area.left(),area.bottom()-foot_height,area.width(),foot_height);
            let has_note=!self.notice.is_empty()||!self.warning.is_empty();
            let mut content=Rect::from_min_max(header.left_bottom(),footer.right_top());
            if has_note{content.max.y-=25.;}
            let (title,en)=if self.library{("样式库","LAYER STYLES")}else if self.group{("图层组样式","组效果按独立合成计算")}else{("图层样式","LAYER STYLE")};
            workbench::title(ui,header,title,if size.x<505.{""}else{en},c);
            let side=if size.x<380.{31.}else{(h-6.).min(47.)};
            if !self.library&&!self.catalog.saving(){let w=if portrait{side+60.}else{side*2.+69.};ui.painter().rect_filled(cell(header.right()-w,header.center().y-1.5,w-54.,3.),0.,workbench::surface(c).fill);}
            let mut strip=section(ui,"style-title",header.shrink2(vec2(10.,1.)));
            strip.with_layout(Layout::right_to_left(Align::Center),|ui|{
                ui.spacing_mut().item_spacing.x=4.;
                close=chrome::tool(ui,Icon::X,"关闭",side,false,!self.writing&&self.intent.is_none());
                if !self.library&&!self.catalog.saving(){
                    chrome::rule(ui,side);
                    if chrome::tool(ui,if self.expanded{Icon::Minimize2}else{Icon::Maximize},"仅看预览",side,self.expanded,true){self.expanded=!self.expanded;}
                    if !portrait&&chrome::tool(ui,Icon::PanelLeft,if self.fold{"展开效果栏"}else{"收起效果栏"},side,self.fold,!self.expanded){self.fold=!self.fold;}
                }
                if self.task.is_some()&&size.x>458.{ui.spinner();}
            });
            ui.painter().hline(footer.x_range(),footer.top(),Stroke::new(1.,c.edge));
            let mut body=section(ui,"style-base",content);
            let mut actions=section(ui,"style-foot",footer.shrink2(vec2(if size.x<410.{6.}else{12.},4.)));
            chrome::skin(&mut actions,d.android);
            let disabled=self.blocked();
            if disabled{body.disable();actions.disable();}
            if self.catalog.saving(){
                let box_width=(content.width()-16.).min(393.);
                let center=Rect::from_center_size(content.center(),vec2(box_width,(content.height()-8.).min(309.)));
                let mut pane=section(&mut body,"style-prompt",center);chrome::skin(&mut pane,d.android);
                egui::ScrollArea::vertical().id_salt("style-prompt-scroll").show(&mut pane,|ui|self.prompt(ui,d,&edit));
            }else if self.library{
                let mut pane=section(&mut body,"style-catalog",content);chrome::skin(&mut pane,d.android);
                self.library_body(&mut pane,d,&mut edit);
                self.library_footer(&mut actions,d,&mut edit);
            }else{
                let snapshot=self.history.current.clone();
                self.layout(&mut body,content,c,d,&mut edit);
                actions.horizontal_centered(|ui|{
                    ui.spacing_mut().item_spacing.x=if size.x<459.{3.}else{7.};
                    self.history_buttons(ui,d);
                    if snapshot.draft!=self.history.current.draft||snapshot.link!=self.history.current.link{edit=self.history.current.clone();}
                    let button_height=(h-10.).min(48.);
                    let save=if size.x<419.{chrome::tool(ui,Icon::Save,"新建样式",31.,false,true)}
                        else{chrome::action(ui,Some(Icon::Save),"新建样式",105.,button_height,false).clicked()};
                    if save{self.catalog.new_draft(d.editor.doc().active_layer());}
                    if size.x>575.&&chrome::action(ui,None,"恢复初始",84.,button_height,true).clicked(){edit=self.history.start.clone();self.controls.reset_focus();}
                    ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
                        let (label,width)=if size.x<460.{("应用",if size.x<340.{57.}else{82.})}else{("应用样式",114.)};
                        apply|=ui.add_enabled_ui(self.stamp.is_some(),|ui|workbench::accept(ui,label,width,button_height)).inner.clicked();
                        close|=chrome::action(ui,None,"取消",if size.x<416.{48.}else{68.},button_height,false).clicked();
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
