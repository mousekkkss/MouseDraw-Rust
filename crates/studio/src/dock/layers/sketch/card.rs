use super::*;
use egui::{Area, Id, Order, ScrollArea};
mod details;

enum Choice {
    Close,
    Visibility,
    Style,
    Selection(bool),
    Gray,
    Edit(super::super::swipe::EditorKind),
    Command(u16),
    Apply(Action),
    Page(Page),
    LinkMask(bool),
    Export,
}

fn geometry(s: Rect, d:&Desk, page: Page, count: usize) -> (Rect, f32, bool) {
    let short = s.height() < 532.;
    let mut row = if short { 49. } else { (s.height() * 0.086).clamp(56., 72.) };
    let rail = if s.width() < 580. { 54. } else { 69. };
    let width = match page {
        Page::More => 316.,
        _ => (s.width() * 0.22).clamp(218., 264.),
    }.min((s.width() - rail - 14.).max(1.));
    let top = s.top() + if !d.projects.tabs.is_empty() && s.height() > 400. { 102. } else { 59. };
    let room = (s.bottom() - top - 7.).max(1.);
    let height = match page {
        Page::Quick => row * 3. + if short { 198. } else { 214. },
        Page::More => {
            // Reserve the heading, mode, two sliders, lock controls, and
            // fixed footer. Only shrink the grid down to usable touch cells.
            let l=d.editor.doc().active_layer();
            let lines=count.div_ceil(3).max(1) as f32;
            let extra=usize::from(l.group)+2*usize::from(l.mask.is_some())+usize::from(width<247.);
            let fixed=(if short {306.}else{319.})+39.*extra as f32;
            row=((room-fixed)/lines-4.).floor().clamp(51.,62.);
            fixed+lines*(row+4.)
        }
        Page::Delete(_) => 169.,
    }.min(room);
    let x = if d.controls.left_handed { s.left() + rail + 7. } else { s.right() - rail - 7. - width };
    (cell(x, top, width, height), row, short)
}

fn header(ui: &mut Ui, panel: &mut LayerPanel, d: &mut Desk, page: Page, short: bool) -> Option<Choice> {
    let c = Chrome::from_visuals(ui.visuals());
    let h = if short { 36. } else { 45. };
    let (mut r, _) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
    if page != Page::Quick {
        let back = cell(r.left(), r.top(), h, h);
        if c.icon(ui,back,"返回图层列表",Icon::ChevronLeft,18.,false).clicked() {
            return Some(Choice::Page(Page::Quick));
        }
        r.min.x += h;
    }
    if panel.edit.is_some() {
        panel.rename(ui,d,r.shrink(3.));
    } else {
        let click = ui.interact(r, ui.make_persistent_id("sketch-rename"), Sense::click());
        if click.hovered() { ui.painter().rect_filled(r,6.,c.hover); }
        let title = &d.editor.doc().active_layer().name;
        let icon = cell(r.right()-24.,r.top(),22.,h);
        glyph(ui,icon,Icon::Pencil,14.,c.sub);
        let caption = Rect::from_min_max(r.min,icon.left_bottom());
        center(ui,caption,title,13.,c.text);
        if click.on_hover_text(title).clicked() {
            return Some(Choice::Apply(Action::Rename));
        }
    }
    None
}

fn blend(ui: &mut Ui, d: &Desk, locked: bool, short: bool) -> Option<Choice> {
    let c = Chrome::from_visuals(ui.visuals());
    let l = d.editor.doc().active_layer();
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(),if short {36.} else {40.}),Sense::hover());
    let r = r.shrink2(vec2(9.,0.));
    ui.painter().rect_filled(r,6.,c.hover);
    let ink = if locked { c.sub } else { c.text };
    center(ui,r,if l.passthrough {"穿透"}else{l.blend.name()},13.,ink);
    glyph(ui,cell(r.right()-29.,r.top(),25.,r.height()),Icon::ChevronDown,13.,ink);
    if locked { return None; }
    let b = ui.interact(r,ui.make_persistent_id("sketch-blend"), Sense::click()).on_hover_text("混合模式");
    let mut command = None;
    popup(ui,"sketch-blend-menu",&b,|ui|{
        ui.set_min_width((r.width()-16.).max(116.));
        ScrollArea::vertical().max_height((ui.ctx().screen_rect().height()*0.48).min(310.))
            .show(ui,|ui| {
                ui.spacing_mut().interact_size.y = 35.;
                if l.group && ui.selectable_label(l.passthrough,"穿透").clicked() {
                    if !l.passthrough { command = Some(Choice::Apply(Action::Pass)); }
                    ui.close_menu();
                }
                for &mode in Blend::ALL {
                    if ui.selectable_label(!l.passthrough && mode==l.blend,mode.name()).clicked() {
                        command = Some(Choice::Apply(Action::Mode(mode)));
                        ui.close_menu();
                    }
                }
            });
    });
    command
}

fn opacity(ui:&mut Ui,panel:&mut LayerPanel,d:&Desk,fill:bool,locked:bool) {
    let l=d.editor.doc().active_layer();
    let stored=if fill {l.fill_opacity}else{l.opacity};
    let id=l.id;
    let current=panel.displayed(id,fill,stored);
    let state=panel.sketch.amount.get_or_insert_with(Default::default);
    let changed=ui.add_enabled_ui(!locked,|ui| state.layer_amount(ui,fill,current)).inner;
    if let Some(value)=changed.filter(|_|!locked) {
        if let Some(s)=&mut panel.scrub && s.id==id && s.fill==fill {
            s.value=value;
        } else {
            panel.scrub=Some(Scrub{
                project:d.projects.current.key, revision:d.editor.revision(),
                selected:panel.selected.clone(),id,fill,value,start:percent(stored),
            });
        }
    }
}

fn quick(ui: &mut Ui, d: &Desk, row: f32) -> Option<Choice> {
    let doc = d.editor.doc();
    let l = doc.active_layer();
    let parent = doc.ancestors(l.id).any(|a| a.locked);
    let locked = l.locked || parent;
    let below = doc.layers.iter().take_while(|x|x.id != l.id).filter(|x|x.parent == l.parent);
    let base = l.clip || below.clone().any(|x|!x.clip);
    let merge = !l.group && below.last().is_some_and(|x|!x.locked && !x.group);
    let clear = !locked && !l.group && !l.lock_pixels && !l.alpha_lock
        && !mousedraw_canvas::effect::editing(l) && paper::background(doc).is_none_or(|p|p.id!=l.id);
    let grid = [
        (if l.visible {"隐藏"}else{"显示"}, if l.visible {Icon::Eye}else{Icon::EyeOff}, true, false, Choice::Visibility),
        ("复制",Icon::Copy,true,false,Choice::Apply(Action::Duplicate)),
        ("清除",Icon::BrushCleaning,clear,false,Choice::Apply(Action::Clear)),
        (if l.locked {"解锁"}else{"锁定"},if l.locked {Icon::Lock}else{Icon::LockOpen},!parent,l.locked,Choice::Apply(Action::Lock)),
        ("合并",Icon::Layers,!locked && merge,false,Choice::Apply(Action::Merge)),
        ("删除",Icon::Trash2,!locked && doc.layers.len()>1,false,Choice::Page(Page::Delete(d.editor.revision()))),
        (if l.clip {"释放"}else{"剪贴"},Icon::CornerDownRight,!locked && base,l.clip,Choice::Apply(Action::Clip)),
        ("选择",Icon::Scan,true,false,Choice::Selection(false)),
        ("蒙版",Icon::CircleDot,!locked,l.mask.is_some(),Choice::Apply(if l.mask.is_some(){Action::EditMask(true)}else{Action::Reveal(true)})),
    ];
    let c = Chrome::from_visuals(ui.visuals());
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(),3.*row+6.),Sense::hover());
    let w = (r.width()-6.)/3.;
    for (i,(name,icon,enabled,checked,choice)) in grid.into_iter().enumerate() {
        let b = cell(r.left()+(i%3) as f32*(w+3.),r.top()+(i/3) as f32*(row+3.),w,row);
        #[cfg(test)]
        ui.data_mut(|m|m.insert_temp(Id::new(("sketch-layer-cell",i)),(b,enabled)));
        let hit = ui.interact(b,ui.make_persistent_id(("sketch-action",i)),
            if enabled {Sense::click()}else{Sense::hover()});
        if checked || (enabled && (hit.hovered() || hit.is_pointer_button_down_on())) {
            ui.painter().rect_filled(b,8.,if checked {c.pink}else{c.hover});
        }
        let ink = if !enabled {c.sub.gamma_multiply(0.46)} else if checked || i==5 && hit.hovered() {c.accent}else{c.text};
        glyph(ui,cell(b.left(),b.top()+3.,w,row-24.),icon,20.,ink);
        center(ui,cell(b.left(),b.bottom()-24.,w,19.),name,12.,ink);
        if enabled && hit.clicked() { return Some(choice); }
    }
    None
}

fn footer(ui: &mut Ui, d: &Desk, page: Page) -> Option<Choice> {
    let c = Chrome::from_visuals(ui.visuals());
    let r = ui.max_rect();
    ui.painter().hline(r.x_range(),r.top(),Stroke::new(1.,c.edge));
    let slot = |x:f32| cell(x-21.,r.top()+1.,42.,r.height()-1.);
    if c.icon(ui,slot(r.left()+21.),"关闭图层属性",Icon::X,17.,false).clicked() {
        return Some(Choice::Close);
    }
    if !mousedraw_canvas::effect::adjustment(d.editor.doc().active_layer())
        && c.icon(ui,slot(r.center().x),"快速导出为 PNG",Icon::Image,18.,false).clicked()
    {
        return Some(Choice::Export);
    }
    let quick = page == Page::Quick;
    if c.icon(ui,slot(r.right()-21.),
        if quick {"更多图层属性"} else {"返回图层属性"},
        if quick {Icon::Ellipsis}else{Icon::ChevronLeft},20.,!quick).clicked()
    {
        return Some(Choice::Page(if quick {Page::More}else{Page::Quick}));
    }
    None
}

fn more(ui: &mut Ui, panel: &mut LayerPanel, d: &Desk, locked: bool, entries: Vec<details::Entry>,row:f32) -> Option<Choice> {
    let l = d.editor.doc().active_layer();
    opacity(ui,panel,d,true,locked);
    if let Some(action)=details::actions(ui,entries,row){return Some(action);}
    ui.separator();
    let toggled=ui.horizontal_wrapped(|ui|{
        for (title,mut on,action) in [
            ("锁定图像像素",l.lock_pixels,Action::Pixels),
            ("锁定位置",l.lock_position,Action::Position),
        ] {
            if ui.add_enabled(!locked, egui::Checkbox::new(&mut on,title)).changed() {
                return Some(Choice::Apply(action));
            }
        }
        None
    }).inner;
    if toggled.is_some(){
        return toggled;
    }
    if l.group {
        let mut pass = l.passthrough;
        if ui.add_enabled(!locked,egui::Checkbox::new(&mut pass,"穿透组混合")).changed() {
            return Some(Choice::Apply(Action::Pass));
        }
    }
    if l.mask.is_some() {
        ui.add_enabled_ui(!locked,|ui|{
            ui.spacing_mut().slider_width = (ui.available_width()-146.).clamp(45.,142.);
            panel.mask_controls(ui,d,l);
        });
    }
    None
}

// On short displays a permanent indicator and page buttons make all rows
// reachable even if the transient system scroll bar has already faded.
fn scroll_help(ui:&mut Ui, painter:&egui::Painter,viewport:Rect, total:f32, offset:f32) -> Option<f32> {
    let max=(total-viewport.height()).max(0.);
    #[cfg(test)]
    ui.data_mut(|m|m.insert_temp(Id::new("sketch-layer-scroll"),(viewport,max,offset)));
    if max<=1.{return None;}
    let c=Chrome::from_visuals(ui.visuals());
    let x=viewport.right()+4.;
    let h=(viewport.height()*viewport.height()/total).max(14.).min(viewport.height());
    let y=viewport.top()+(viewport.height()-h)*(offset/max).clamp(0.,1.);
    painter.vline(x,viewport.y_range(),Stroke::new(2.,c.edge));
    painter.vline(x,y..=y+h,Stroke::new(3.,c.sub));
    let foot=ui.max_rect();
    if foot.width()<208.{return None;}
    let step=(viewport.height()-48.).max(52.);
    for (dir,label,icon,visible) in [
        (-1.,"上一页",Icon::ChevronUp,offset>1.),
        (1.,"下一页",Icon::ChevronDown,offset<max-1.),
    ] {
        if !visible { continue; }
        let center=foot.center()+vec2(dir*(foot.width()-42.)*0.25,0.);
        let r=Rect::from_center_size(center,vec2(40.,40.));
        #[cfg(test)]
        ui.data_mut(|m|m.insert_temp(Id::new(("sketch-layer-scroll",label)),r));
        if c.icon(ui,r,label,icon,16.,false).clicked(){
            return Some((offset+dir*step).clamp(0.,max));
        }
    }
    None
}

fn confirmation(ui: &mut Ui, d: &Desk) -> Option<Choice> {
    let l = d.editor.doc().active_layer();
    let c = Chrome::from_visuals(ui.visuals());
    let r = ui.max_rect();
    let title = if l.group {"删除组及其中的图层？"} else {"删除这个图层？"};
    center(ui,cell(r.left(),r.top()+4.,r.width(),34.),title,14.,c.text);
    center(ui,cell(r.left(),r.top()+41.,r.width(),32.),&l.name,12.,c.sub);
    let w = (r.width()-9.)*0.5;
    let cancel = cell(r.left(),r.bottom()-48.,w,42.);
    let delete = cell(r.right()-w,r.bottom()-48.,w,42.);
    #[cfg(test)]
    ui.data_mut(|m|m.insert_temp(Id::new("sketch-delete-prompt"),(cancel,delete)));
    if ui.put(cancel,egui::Button::new("取消")).clicked() {
        return Some(Choice::Page(Page::Quick));
    }
    if ui.put(delete,egui::Button::new(egui::RichText::new("确认删除").color(c.accent))
        .fill(c.pink)).clicked()
    {
        return Some(Choice::Apply(Action::Remove));
    }
    None
}

fn current(d: &Desk, card: Card) -> bool {
    let doc = d.editor.doc();
    visible(d) && d.projects.current.key == card.project && doc.active == card.target
        && !doc.edit_mask && !d.shell.adjust.modal() && !d.projects.modal() && !d.close
        && !d.shell.settings && !d.catalogue.studio && !d.filters.modal() && !d.edits.modal()
        && !d.typography.modal() && !d.paths.modal() && !d.selections.modal()
        && !d.styles.modal() && !d.geometry.modal() && !d.history_tools.modal()
        && !d.interchange.modal() && !d.materials.modal() && !d.ai.modal()
        && match card.page {
            Page::Delete(revision) => d.editor.revision()==revision && doc.layers.len()>1
                && !doc.active_layer().locked && !doc.ancestors(card.target).any(|l|l.locked)
                && !d.editor.drawing() && !d.paint.busy(),
            _ => true,
        }
}

impl LayerPanel {
    pub(in crate::dock::layers) fn sketch_panel(&mut self, ctx: &Context, d: &mut Desk) {
        let Some(card) = self.sketch.card else {return;};
        if self.options_open || self.multi || !self.selected.is_empty() || !current(d,card) {
            self.drop_card();
            return;
        }
        let s = ctx.screen_rect();
        let entries=if card.page==Page::More {details::cells(self,d)}else{Vec::new()};
        let (bounds,row,short) = geometry(s,d,card.page,entries.len());
        if bounds.height()<85. || bounds.width()<142. {self.drop_card();return;}
        let revision=d.editor.revision();
        if self.sketch.press.is_some_and(|key|key!=(revision,bounds)){
            self.drop_card();
            return;
        }
        if ctx.input(|i| i.pointer.any_pressed()
            && i.pointer.press_origin().is_some_and(|p|bounds.contains(p))) {
            self.sketch.press=Some((revision,bounds));
        }
        let c = Chrome::from_visuals(&ctx.style().visuals);
        let mode = match card.page {Page::Quick=>0,Page::More=>1,Page::Delete(_)=>2};
        let action = Area::new(Id::new(("sketch-layer-card",card.project,card.target,mode)))
            .fixed_pos(bounds.min).constrain(false).movable(false).fade_in(false)
            .order(Order::Middle).default_size(bounds.size())
            .show(ctx, |ui| {
                ui.set_max_size(bounds.size());
                ui.set_min_size(bounds.size());
                let r = Rect::from_min_size(ui.min_rect().min,bounds.size());
                #[cfg(test)]
                ui.data_mut(|m|m.insert_temp(Id::new("sketch-layer-card-frame"),r));
                ui.painter().rect_filled(r.translate(vec2(0.,5.)).expand(2.),10.,C::from_black_alpha(38));
                ui.painter().rect(r,10.,c.sheet,Stroke::new(1.,c.edge),StrokeKind::Inside);
                if matches!(card.page,Page::Delete(_)) {
                    return confirmation(&mut section(ui,"confirm",r.shrink(10.)),d);
                }
                let foot = cell(r.left()+7.,r.bottom()-46.,r.width()-14.,42.);
                let body = cell(r.left()+8.,r.top()+4.,r.width()-16.,r.height()-52.);
                let mut content = section(ui,"content",body);
                let mut scroll=ScrollArea::vertical().auto_shrink([false,false]);
                if let Some(offset)=self.sketch.scroll.take() {
                    scroll=scroll.vertical_scroll_offset(offset);
                }
                let selected = scroll.show(&mut content, |ui| {
                    ui.set_clip_rect(ui.clip_rect().intersect(body));
                    ui.spacing_mut().item_spacing=vec2(4.,3.);
                    ui.spacing_mut().interact_size.y=36.;
                    if let Some(cmd)=header(ui,self,d,card.page,short){return Some(cmd);}
                    let parent=d.editor.doc().ancestors(card.target).any(|p|p.locked);
                    let locked=d.editor.doc().active_layer().locked||parent;
                    if let Some(cmd)=blend(ui,d,locked,short){return Some(cmd);}
                    opacity(ui,self,d,false,locked);
                    if card.page==Page::Quick { quick(ui,d,row) }
                    else { more(ui,self,d,locked,entries,row) }
                });
                let mut bar=section(ui,"tools",foot);
                self.sketch.scroll=scroll_help(&mut bar,ui.painter(),body,selected.content_size.y,selected.state.offset.y);
                if self.sketch.scroll.is_some(){ctx.request_repaint();}
                selected.inner.or_else(||footer(&mut bar,d,card.page))
            }).inner;
        let cancel=ctx.input(|i| !i.focused || i.key_pressed(Key::Escape)
            || i.events.iter().any(|e|matches!(e,egui::Event::PointerButton{pressed:false,pos,..} if !s.contains(*pos))));
        if cancel || !ctx.input(|i| i.pointer.any_down()) {
            self.sketch.press=None;
            self.finish_scrub(d,cancel);
            self.finish_mask(d,cancel);
        }
        if cancel || !current(d,card) {self.drop_card();return;}
        let Some(command)=action else{return;};
        match command {
            Choice::Close => {self.drop_card();}
            Choice::Visibility => edit(d,"切换图层显示",|doc|{
                doc.active_mut().visible = !doc.active_layer().visible;
            }),
            Choice::Apply(a) => {
                if matches!(a,Action::Duplicate|Action::Clear|Action::Merge|Action::Remove|
                    Action::LoadMask|Action::Reveal(_)|Action::EditMask(_)) {
                    self.drop_card();
                }
                self.run(d,a);
            }
            Choice::LinkMask(link) => edit(d,"链接蒙版",|doc|doc.active_mut().mask_linked=link),
            Choice::Selection(mask) => {
                self.drop_card();
                if !mask && d.editor.doc().active_layer().group {
                    d.group_selection();
                } else {
                    d.load_layer_alpha(card.target,mask,egui::Modifiers::NONE);
                }
            }
            Choice::Style => {self.drop_card();d.layer_style();}
            Choice::Gray => {self.drop_card();d.mask_grayscale();}
            Choice::Edit(kind) => {self.drop_card();kind.open(d,card.target);}
            Choice::Command(138) => {self.invoke(d,138);}
            Choice::Command(128) => {self.drop_card();self.invoke(d,128);}
            Choice::Command(code) => {self.drop_card();d.run_command(code);}
            Choice::Page(page) => {
                self.edit=None;
                self.sketch.scroll=Some(0.);
                self.sketch.amount=None;
                self.sketch.card=Some(Card{page,..card});
            }
            Choice::Export => {
                self.drop_card();
                d.delivery("layerPng");
            }
        }
        ctx.request_repaint();
    }
}
