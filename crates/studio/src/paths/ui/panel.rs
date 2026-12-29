use super::*;

pub(super) fn thumbnail(ui:&Ui,rect:Rect,v:&Vector,accent:C,nodes:bool,scale:f32,offset:egui::Vec2){
    let Some(bounds)=v.bounds()else{return;};
    let extent=bounds.size();
    let zoom=(rect.width()/extent.x.max(1.)as f32).min(rect.height()/extent.y.max(1.)as f32)*0.82*scale;
    let map=|q:Point|{
        let d=q-bounds.center();
        rect.center()+vec2(d.x as f32,d.y as f32)*zoom+offset
    };
    let painter=ui.painter_at(rect);
    let mut budget=if nodes{10000usize}else{2200};
    for c in &v.items{
        if budget<2{break;}
        let Ok(pts)=c.flatten((0.65/zoom as f64).clamp(0.01,12.),budget)else{continue;};
        budget=budget.saturating_sub(pts.len());
        let coords=pts.into_iter().map(map).collect::<Vec<_>>();
        let s=Stroke::new(if nodes{1.6}else{1.25},accent);
        if c.closed{painter.add(egui::Shape::closed_line(coords,s));}
        else{painter.add(egui::Shape::line(coords,s));}
        if nodes&&c.nodes.len()<320{
            for k in &c.nodes{
                let q=map(k.at);
                painter.rect_filled(Rect::from_center_size(q,vec2(5.,5.)),0.5,accent);
            }
        }
    }
}
enum Act{
    Focus(Target),Load(Target),Edit(Target),Save,Rename,Remove,Shift(i32),Clip,
    New(u16),Mask,Shape,Work,Copy,Paste,Props,Toggle,
}
fn row(ui:&mut Ui,name:&str,target:Target,v:&Vector,d:&Desk,clip:bool)->Option<Act>{
    let active=d.paths.current==target;
    let width=ui.available_width().max(120.);
    let (rect,hit)=ui.allocate_exact_size(vec2(width,if d.android{58.}else{48.}),Sense::click());
    if ui.is_rect_visible(rect){
        let c=widgets::color(ui);
        let bg=if active{c.pink}else if hit.hovered(){c.hover}else{c.field};
        let ink=if active{c.accent}else{c.text};
        ui.painter().rect_filled(rect,5.,bg);
        let thumb=Rect::from_min_size(rect.min+vec2(6.,5.),vec2(45.,rect.height()-10.));
        ui.painter().rect_filled(thumb,3.,c.mist);
        thumbnail(ui,thumb,v,ink,false,1.,egui::Vec2::ZERO);
        let x=thumb.right()+9.;
        let sub=match target{
            Target::Work=>"工作路径",Target::Named(_) if clip=>"剪贴路径",Target::Named(_)=>"存储的路径",
            Target::Layer(_)=>if v.ink{"矢量图层"}else{"形状路径"},_=>"矢量蒙版"
        };
        let text=ui.painter_at(Rect::from_min_max(pos2(x,rect.top()),rect.right_bottom()-vec2(6.,0.)));
        text.text(pos2(x,rect.center().y-8.),Align2::LEFT_CENTER,name,FontId::proportional(13.),ink);
        text.text(pos2(x,rect.center().y+9.),Align2::LEFT_CENTER,format!("{sub} · {} 个轮廓",v.items.len()),FontId::proportional(11.),c.sub);
    }
    if crate::widgets::double(&hit){Some(Act::Edit(target))}
    else if hit.clicked()&&ui.input(|i|i.modifiers.command||i.modifiers.ctrl){Some(Act::Load(target))}
    else if hit.clicked(){Some(Act::Focus(target))}else{None}
}
fn preview(ui:&mut Ui,v:Option<&Vector>,height:f32){
    let id=ui.id().with("path-camera");
    let (mut scale,mut offset)=ui.data(|d|d.get_temp::<(f32,egui::Vec2)>(id)).unwrap_or((1.,egui::Vec2::ZERO));
    ui.horizontal(|ui|{
        ui.strong("轮廓预览");
        if widgets::icon(ui,Icon::ZoomOut,"缩小",false,32.).clicked(){scale/=1.25;}
        if widgets::icon(ui,Icon::ZoomIn,"放大",false,32.).clicked(){scale*=1.25;}
        if widgets::icon(ui,Icon::Maximize,"适合窗口",false,32.).clicked(){scale=1.;offset=egui::Vec2::ZERO;}
        ui.small(format!("{:.0}%",100.*scale));
    });
    let (area,hit)=ui.allocate_exact_size(vec2(ui.available_width(),height),Sense::click_and_drag());
    let c=widgets::color(ui);
    ui.painter().rect_filled(area,6.,c.mist);
    if hit.hovered(){
        let (pan,mul)=ui.input(|i|(i.smooth_scroll_delta.y,i.zoom_delta()));
        scale*=(pan*0.0016).exp()*mul;
    }
    if hit.dragged(){offset+=hit.drag_delta();}
    if crate::widgets::double(&hit){scale=1.;offset=egui::Vec2::ZERO;}
    scale=scale.clamp(0.1,32.);
    if let Some(v)=v{thumbnail(ui,area,v,c.accent,true,scale,offset);}
    else{ui.painter().text(area.center(),Align2::CENTER_CENTER,"暂无路径",FontId::proportional(14.),c.sub);}
    ui.data_mut(|d|d.insert_temp(id,(scale,offset)));
}

impl Desk{
    pub(super) fn path_panel(&mut self,ctx:&Context){
        let screen=ctx.screen_rect();let mut show=true;
        let width=(screen.width()-30.).clamp(228.,328.);
        egui::Window::new("路径").id("paths-palette".into()).open(&mut show)
            .default_pos(pos2((screen.right()-width-41.).max(4.),screen.top()+105.))
            .default_width(width).min_width(215.).resizable(true).show(ctx,|ui|{
                let height=(screen.height()*0.36).clamp(95.,385.);
                self.panel_body(ui,height)
            });
        self.paths.panel=show;
    }
    pub(super) fn workspace_body(&mut self,ui:&mut Ui){
        let width=ui.available_width();
        let height=(ui.ctx().screen_rect().height()-188.).clamp(170.,555.);
        if width>706.{
            ui.horizontal_top(|ui|{
                ui.vertical(|ui|{
                    ui.set_width(width-375.);
                    preview(ui,self.paths.source(),height-43.);
                });
                ui.vertical(|ui|{ui.set_width(360.);self.panel_body(ui,(height-191.).max(96.));});
            });
        }else{
            preview(ui,self.paths.source(),(height*0.46).max(112.));
            self.panel_body(ui,(height*0.38).max(96.));
        }
    }
    pub(crate) fn docked_paths(&mut self,ui:&mut Ui,r:egui::Rect){
        let mut sheet=crate::dock::chrome::section(ui,"paths-docked",r.shrink2(vec2(6.,4.)));
        sheet.spacing_mut().item_spacing=vec2(3.,3.);
        egui::ScrollArea::vertical().id_salt("path-actions").auto_shrink([false,false]).show(&mut sheet,|ui|{
            self.panel_body(ui,(r.height()-128.).max(72.));
        });
    }
    fn panel_body(&mut self,ui:&mut Ui,height:f32){
        if let Some((_,e))=&self.paths.error{ui.colored_label(widgets::color(ui).accent,e);}
        let Some(index)=self.paths.index.as_ref()else{
            if self.paths.reading.is_some(){ui.spinner();}return;
        };
        let mut act=None;
        let active=self.editor.doc().active;
        let name=&self.editor.doc().active_layer().name;
        let selected=self.paths.source().is_some();
        let named=matches!(self.paths.current,Target::Named(_));
        let mobile=self.android||self.shell.active_layout!=crate::shell::Mode::Desktop;
        let size=if mobile{38.}else{28.};
        ui.horizontal_wrapped(|ui|{
            let (icon,label)=if self.paths.visible{(Icon::Eye,"隐藏轮廓")}else{(Icon::EyeOff,"显示轮廓")};
            if widgets::icon(ui,icon,label,self.paths.visible,size).clicked(){act=Some(Act::Toggle);}
            if ui.selectable_label(self.paths.prefs.handles,"锚点").clicked(){self.paths.prefs.handles=!self.paths.prefs.handles;}
            if widgets::icon(ui,Icon::PenTool,"钢笔",self.input.extra==Some(288),size).clicked(){act=Some(Act::New(288));}
            if widgets::icon(ui,Icon::Spline,"直接选择",self.input.extra==Some(290),size).clicked(){act=Some(Act::New(290));}
            if widgets::icon(ui,Icon::SlidersHorizontal,"路径设置",false,size).clicked(){act=Some(Act::New(295));}
        });
        egui::ScrollArea::vertical().id_salt("paths-table").max_height(height).auto_shrink([false,false]).show(ui,|ui|{
            ui.spacing_mut().item_spacing.y=3.;
            let mut draw=|ui:&mut Ui,name:&str,t,v:&Vector,clip|{
                if let Some(a)=row(ui,name,t,v,self,clip){act=Some(a);}
            };
            if let Some(v)=&index.work{draw(ui,"工作路径",Target::Work,v,false);}
            for p in &index.named.items{
                let clip=index.named.clip.as_ref().is_some_and(|c|c.id==p.id);
                draw(ui,&p.name,Target::Named(p.id.clone()),&p.vector,clip);
            }
            if let Some(m)=&index.mask{draw(ui,name,Target::Mask(active),&m.vector,false);}
            if let Some(v)=&index.shape{draw(ui,name,Target::Layer(active),v,false);}
            if index.work.is_none()&&index.mask.is_none()&&index.shape.is_none()&&index.named.items.is_empty(){
                ui.add_space(15.);ui.vertical_centered(|ui|{
                    ui.strong("还没有路径");
                    ui.label("用钢笔或形状工具绘制，也可以从选区建立工作路径。");
                });
            }
        });
        ui.separator();
        ui.horizontal_wrapped(|ui|{
            if widgets::icon(ui,Icon::Plus,"从选区建立工作路径",false,size).clicked(){act=Some(Act::New(415));}
            ui.add_enabled_ui(selected,|ui|{
                if widgets::icon(ui,Icon::CircleDashed,"载入选区",false,size).clicked(){act=Some(Act::New(416));}
                if widgets::icon(ui,Icon::Brush,"填充路径",false,size).clicked(){act=Some(Act::New(417));}
                if widgets::icon(ui,Icon::Pencil,"描边路径",false,size).clicked(){act=Some(Act::New(418));}
                if widgets::icon(ui,Icon::Save,"存储路径",false,size).clicked(){act=Some(Act::Save);}
                if widgets::icon(ui,Icon::Trash2,"删除路径",false,size).clicked(){act=Some(Act::Remove);}
            });
        });
        ui.horizontal_wrapped(|ui|{
            if ui.add_enabled(selected,egui::Button::new("画笔描边")).clicked(){act=Some(Act::New(419));}
            if ui.add_enabled(selected,egui::Button::new("沿路径擦除")).clicked(){act=Some(Act::New(420));}
            ui.menu_button("管理",|ui|{
                for (allowed,title,command) in [
                    (named,"重命名",Act::Rename),(named,"上移",Act::Shift(-1)),(named,"下移",Act::Shift(1)),
                    (named,"设为剪贴路径",Act::Clip),(selected,"复制路径",Act::Copy),
                    (self.paths.clipboard.is_some(),"粘贴为工作路径",Act::Paste),(selected,"用作工作路径",Act::Work),
                    (selected,"转换为形状图层",Act::Shape),(selected,"建立矢量蒙版",Act::Mask),
                    (matches!(self.paths.current,Target::Mask(_)),"矢量蒙版属性",Act::New(151)),
                    (self.paths.source().is_some_and(|v|v.items.iter().any(|c|c.shape.is_some())),"实时形状属性",Act::Props)
                ]{if ui.add_enabled(allowed,egui::Button::new(title)).clicked(){act=Some(command);ui.close_menu();}}
            });
        });
        if let Some(v)=self.paths.source(){ui.small(format!("{} 个轮廓 · {} 个锚点",v.items.len(),v.items.iter().map(|c|c.nodes.len()).sum::<usize>()));}
        if let Some(e)=&self.paths.failed{ui.colored_label(widgets::color(ui).accent,e);}
        if let Some(action)=act&&let Err(e)=self.panel_action(action){self.message=e.clone();self.paths.failed=Some(e);}
    }
    fn panel_action(&mut self,act:Act)->Result<(),String>{
        if self.paths.busy()||self.paths_captured(){return Ok(());}
        let target=self.paths.current.clone();
        let book=||self.paths.index.as_ref().map(|i|i.named.clone()).ok_or("未找到路径目录");
        let mut next=None;
        match act{
            Act::Focus(t)=>self.paths.focus(t),
            Act::Toggle=>self.paths.visible=!self.paths.visible,
            Act::Load(t)=>self.path_selection(t,Mode::Replace,0.,true),
            Act::Edit(t)=>{self.paths.focus(t);self.paths_command(290);}
            Act::Copy=>{self.paths.clipboard=self.paths.source().cloned();}
            Act::Paste=>if let Some(v)=self.paths.clipboard.clone(){
                self.path_job("粘贴工作路径",move|d,w|operations::install(d,Target::Work,v,w));
            }
            Act::Save=>next=Some(Dialog::Save("路径".into())),
            Act::Remove=>next=Some(Dialog::Remove),
            Act::Rename=>if let Target::Named(id)=target{
                let name=book()?.items.into_iter().find(|r|r.id==id).ok_or("原路径不存在")?.name;
                next=Some(Dialog::Rename(name));
            }
            Act::Clip=>next=Some(Dialog::Clip(book()?.clip.map_or(0.,|c|c.flatness))),
            Act::Shift(dir)=>if let Target::Named(ref id)=target{
                let mut b=book()?;
                let i=b.items.iter().position(|r|&r.id==id).ok_or("原路径不存在")?;
                let j=(i as i32+dir).clamp(0,b.items.len()as i32-1)as usize;
                if i!=j{b.items.swap(i,j);self.replace_book(b,target);}
            }
            Act::Mask=>self.mask_from_path(0),
            Act::Shape=>self.duplicate_path_to(target,Target::New(false)),
            Act::Work=>self.duplicate_path_to(target,Target::Work),
            Act::Props=>{
                let data=self.paths.source().ok_or("请先选择形状")?;
                let idx=self.paths.chosen.first().copied().or_else(||data.items.iter().position(|c|c.shape.is_some())).ok_or("请先选择形状")?;
                let g=data.items.get(idx).and_then(|c|c.shape.clone()).ok_or("请选择带实时属性的形状")?;
                next=Some(Dialog::Geometry(idx,Box::new(g)));
            }
            Act::New(id)=>{self.paths_command(id);}
        }
        if let Some(d)=next{self.paths.show_dialog(d);}
        Ok(())
    }
}
