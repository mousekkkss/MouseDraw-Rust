use super::*;
use crate::dock::chrome::glyph;
use egui::{Area,Id,Order,Response,UiBuilder};

/// The home and page controls have no panel. Their usable touch rectangles
/// stay the same when a canvas rotation moves the sheet behind an icon.
fn floating(ctx:&Context,key:&str,r:Rect,body:impl FnOnce(&mut Ui,Rect)){
    Area::new(Id::new(key)).order(Order::Middle).movable(false).constrain(false)
        .fixed_pos(r.min).default_size(r.size()).fade_in(false).show(ctx,|ui|{
            ui.set_min_size(r.size());
            ui.set_max_size(r.size());
            ui.set_clip_rect(ui.clip_rect().intersect(r));
            body(ui,r);
        });
}
fn floating_color(d:&Desk,at:Pos2,selected:bool)->C{
    if selected{return BLUE}
    if d.view.hit(at){
        let light=d.editor.doc().paper.is_none_or(|[r,g,b,_]|u32::from(r)+2*u32::from(g)+u32::from(b)>122000);
        if light{return C::from_gray(146)}
    }else if d.shell.light(){return C::from_gray(106)}
    C::WHITE
}
fn floating_icon(d:&Desk,ui:&Ui,r:Rect,symbol:Icon,tip:&str,active:bool)->Response{
    let hit=ui.interact(r,ui.id().with(tip),Sense::click());
    let tint=floating_color(d,r.center(),active||hit.is_pointer_button_down_on());
    glyph(ui,r.translate(vec2(0.,1.3)),symbol,23.,C::from_black_alpha(66));
    glyph(ui,r,symbol,23.,tint);
    hit.on_hover_text(tip)
}
pub(super) fn island(ctx:&Context,key:impl std::hash::Hash,r:Rect,front:bool,body:impl FnOnce(&mut Ui,Rect)){
    let order=if front{Order::Foreground}else{Order::Middle};
    Area::new(Id::new(key)).order(order).movable(false).constrain(false)
        .fixed_pos(r.min).default_size(r.size()).fade_in(false).show(ctx,|ui|{
            ui.set_min_size(r.size());
            ui.set_max_size(r.size());
            *ui.visuals_mut()=egui::Visuals::dark();
            ui.spacing_mut().interact_size.y=34.;
            let radius=if r.size()==Vec2::splat(46.){23.}else if front{19.}else{16.};
            for i in [5.,3.,1.]{
                ui.painter().rect_filled(r.translate(vec2(0.,2.)).expand(i),radius+i,C::from_black_alpha(13));
            }
            ui.painter().rect_filled(r,radius,BASE);
            ui.set_clip_rect(ui.clip_rect().intersect(r));
            body(ui,r);
        });
}
pub(super) fn icon(ui:&Ui,r:Rect,symbol:Icon,tip:&str,active:bool,size:f32)->Response{
    let response=ui.interact(r,ui.id().with(tip),Sense::click());
    if active||response.hovered()||response.is_pointer_button_down_on(){
        let color=if active{C::from_rgb(53,79,103)}else{C::from_white_alpha(18)};
        ui.painter().rect_filled(r.shrink(3.),11.,color);
    }
    glyph(ui,r,symbol,size,if active{FOCUS}else{TEXT});
    response.on_hover_text(tip)
}
pub(super) fn catalog_rect(screen:Rect)->Rect{
    let size=(screen.size()-vec2(18.,16.)).max(Vec2::splat(1.)).min(vec2(390.,688.));
    Rect::from_min_size(screen.right_top()+vec2(-9.-size.x,8.),size)
}
pub(super) fn center_bar(screen:Rect,reserve:f32,tabs:bool)->Rect{
    let width=(screen.width()-16.).clamp(1.,292.);
    let right=screen.right()-reserve-212.;
    let x=screen.center().x-width*0.5;
    let single=right-width>=screen.left()+120.;
    let x=if single{x.min(right-width)}else{x};
    let y=if single{8.}else if tabs{119.}else{62.};
    Rect::from_min_size(pos2(x,screen.top()+y),vec2(width,61.))
}
pub(super) fn avoid_rail(mut r:Rect,screen:Rect,rail:f32,left:bool)->Rect{
    if rail<=0.||r.bottom()<=screen.top()+54.{return r}
    let start=screen.left()+8.+if left{rail}else{0.};
    let end=screen.right()-8.-if left{0.}else{rail};
    let width=r.width().min((end-start).max(1.));
    r.min.x=r.left().min(end-width).max(start);
    r.max.x=r.min.x+width;
    r
}
pub(super) fn sub(ui:&mut Ui,r:Rect,key:&str)->Ui{
    ui.new_child(UiBuilder::new().id_salt(key).max_rect(r)
        .layout(egui::Layout::top_down(egui::Align::Min)))
}
fn close_icon(ui:&Ui,r:Rect){
    let c=r.right_top()+vec2(-10.,10.);
    ui.painter().circle_filled(c,7.,C::from_gray(91));
    for sign in [-1.,1.]{
        let d=vec2(2.5,2.5*sign);
        ui.painter().line_segment([c-d,c+d],Stroke::new(1.3,TEXT));
    }
}
enum Badge{Close(Aux),Magnet,Grid,Sample}
impl Desk{
    pub(crate) fn creative_ui(&mut self,ctx:&Context){
        if self.creative.suspended{self.tracing.suspend(false);self.creative.suspended=false;}
        self.creative.switch(self.projects.current.key,self.editor.doc().dimensions());
        self.creative.bounds.clear();
        let selecting=self.creative_selecting();
        if self.geometry.active()||self.creative_filling()||selecting&&!self.creative_selection_brush(){
            self.creative.pane=None;
            self.creative.picker=None;
            self.creative.handles.clear();
            return
        }
        let screen=ctx.screen_rect();
        let pane=self.creative.pane;
        let reserve=self.shell.window_width();
        let tabs=!self.projects.tabs.is_empty();
        let base=center_bar(screen,reserve,tabs);
        let mut center=base;
        let gear=self.current_aux().is_some();
        let home=Rect::from_min_size(screen.min+vec2(8.,8.),Vec2::splat(46.));
        let cog=home.translate(vec2(53.,0.));
        let right=screen.right()-9.-reserve;
        let strip=Rect::from_min_max(pos2((right-200.).max(if gear{cog.right()+5.}else{home.right()+5.}),home.top()),pos2(right,home.bottom()));
        if self.shell.options.creative_anchor.is_some(){
            let mut pos=crate::shell::position(self.shell.options.creative_anchor,base.min,screen,base.size());
            let shifted=Rect::from_min_size(pos,base.size());
            if shifted.intersects(strip)||shifted.intersects(home)||(gear&&shifted.intersects(cog)){
                pos.y=base.top().max(home.bottom()+6.);
            }
            center=Rect::from_min_size(pos,base.size());
            if tabs&&center.bottom()>screen.top()+72.&&center.top()<screen.top()+115.{
                center=base;
            }
        }
        if selecting{
            center=Rect::from_center_size(center.center(),vec2(center.width().min(208.),center.height()));
        }else{
            center=avoid_rail(center,screen,self.creative_rail_width(screen),self.controls.left_handed);
        }
        self.creative.bounds.push(center);
        if !selecting{
        self.creative.bounds.extend([home,strip]);
        floating(ctx,"creative-home",home,|ui,r|{
            let button=ui.interact(r,ui.id().with("home"),Sense::click()).on_hover_text("主页");
            let center=r.center();
            let path=[(-10.,-1.),(0.,-10.),(10.,-1.),(8.,-2.),(8.,8.),(3.,8.),(3.,2.),(-3.,2.),(-3.,8.),(-8.,8.),(-8.,-2.),(-10.,-1.)];
            let points=path.map(|(x,y)|center+vec2(x,y));
            let tint=floating_color(self,center,button.is_pointer_button_down_on());
            let shadow=points.map(|q|q+vec2(0.,1.3));
            ui.painter().add(egui::Shape::line(shadow.to_vec(),Stroke::new(1.7,C::from_black_alpha(66))));
            ui.painter().add(egui::Shape::line(points.to_vec(),Stroke::new(1.7,tint)));
            if button.clicked(){self.creative.pane=None;self.show_gallery();}
        });
        if gear{
            self.creative.bounds.push(cog);
            floating(ctx,"creative-gear",cog,|ui,r|{
                if floating_icon(self,ui,r,Icon::Settings,"辅助设置",pane==Some(Pane::Parameters)).clicked(){self.creative_panel(Pane::Parameters);}
            });
        }
        }
        self.brush_bar(ctx,center);
        if !selecting{
        floating(ctx,"creative-strip",strip,|ui,r|{
            let w=r.width()/4.;
            for (i,(ic,label,selected)) in [
                (Icon::DraftingCompass,"创作",pane==Some(Pane::Catalog)),(Icon::Pencil,"编辑",pane==Some(Pane::Edit)),
                (Icon::Layers,"图层",self.panel),(Icon::Ellipsis,"更多",pane==Some(Pane::More)),
            ].into_iter().enumerate(){
                let cell=Rect::from_min_size(r.min+vec2(i as f32*w,0.),vec2(w,r.height()));
                if floating_icon(self,ui,cell,ic,label,selected).clicked(){
                    match i{
                        0=>self.creative_panel(Pane::Catalog),1=>self.creative_panel(Pane::Edit),
                        2=>{self.creative.pane=None;self.run_command(316);}
                        _=>self.creative_panel(Pane::More),
                    }
                }
            }
        });
        let y=(base.bottom()+8.).max(screen.top()+if tabs{119.}else{66.});
        self.badges(ctx,screen,y);
        self.navigator_ui(ctx,screen);
        }
        let Some(current)=self.creative.pane else{return};
        let rect=match current{
            Pane::Catalog|Pane::Edit=>catalog_rect(screen),
            Pane::Parameters|Pane::Size|Pane::Power=>{
                let simple=current!=Pane::Parameters;
                let top=if simple{
                    if center.bottom()+148.>screen.bottom(){(center.top()-140.).max(screen.top()+8.)}
                    else{center.bottom()+8.}
                }else{home.bottom()+9.};
                let w=(screen.width()-18.).clamp(1.,306.);
                let h=(screen.bottom()-top-8.).clamp(1.,if simple{132.}else{472.});
                let x=if simple{(center.center().x-w*0.5).min(screen.right()-w-9.).max(screen.left()+9.)}else{screen.left()+9.};
                Rect::from_min_size(pos2(x,top),vec2(w,h))
            }
            Pane::More=>{
                let w=(screen.width()-18.).clamp(1.,248.);
                let h=(screen.height()-74.).clamp(1.,600.);
                Rect::from_min_size(screen.right_top()+vec2(-w-9.,62.),vec2(w,h))
            }
        };
        let outside=pane==Some(current)&&ctx.input(|i|i.pointer.any_pressed()
            &&i.pointer.interact_pos().is_some_and(|p|!rect.contains(p)&&!self.creative.bounds.iter().any(|a|a.contains(p))));
        if outside&&!ctx.memory(|m|m.any_popup_open()){
            self.creative.pane=None;
            ctx.request_repaint();
            return
        }
        island(ctx,"creative-popup",rect,true,|ui,r|{
            let title=match current{
                Pane::Catalog=>"创作",Pane::Parameters=>"辅助设置",Pane::Size=>"笔径",
                Pane::Power if !selecting&&self.input.extra!=Some(275)&&self.tool==mousedraw_ink::Tool::Smudge=>"涂抹力度",Pane::Power=>"不透明度",
                Pane::Edit=>"编辑",Pane::More=>"更多",
            };
            let top=r.top()+25.;
            let exit=Rect::from_center_size(pos2(r.right()-26.,top),Vec2::splat(42.));
            if icon(ui,exit,Icon::X,"关闭菜单",false,19.).clicked(){self.creative.pane=None;return}
            let grid=matches!(current,Pane::Catalog|Pane::Edit);
            if grid{
                let symbol=if current==Pane::Catalog{Icon::DraftingCompass}else{Icon::Pencil};
                glyph(ui,Rect::from_center_size(pos2(r.left()+28.,top),Vec2::splat(35.)),symbol,23.,TEXT);
            }
            let offset=if grid{50.}else{17.};
            ui.painter().text(pos2(r.left()+offset,top),Align2::LEFT_CENTER,title,FontId::proportional(18.),TEXT);
            if grid{self.creative_catalog(ui,r,current==Pane::Edit);return}
            let inner=Rect::from_min_max(r.min+vec2(15.,51.),r.max-vec2(13.,11.));
            let mut body=sub(ui,inner,"creative-body");
            body.set_clip_rect(body.clip_rect().intersect(inner));
            egui::ScrollArea::vertical().id_salt(("creative-scroll",current as u8)).auto_shrink([false,false])
                .show(&mut body,|u|{
                    u.spacing_mut().item_spacing=vec2(8.,7.);
                    u.spacing_mut().interact_size.y=35.;
                    u.spacing_mut().slider_width=(inner.width()-92.).max(42.);
                    match current{
                        Pane::More=>self.creative_commands(u),
                        Pane::Size|Pane::Power=>self.precise_control(u,current),
                        Pane::Parameters=>self.creative_controls(u),
                        Pane::Catalog|Pane::Edit=>{}
                    }
                });
        });
    }
    fn creative_commands(&mut self,ui:&mut Ui){
            if ui.button("工作台设置…").clicked(){self.creative.pane=None;self.shell.settings=true;}
            if self.shell.options.creative_anchor.is_some()&&ui.button("浮条归位").clicked(){
                self.shell.options.creative_anchor=None;
                self.creative.pane=None;
            }
            if ui.button("返回常规布局").clicked(){self.creative_toggle();return}
            ui.separator();
            self.tool_menu(ui);
    }
    fn badges(&mut self,ctx:&Context,screen:Rect,mut y:f32){
        let left=self.controls.left_handed;
        let reserve=self.creative_rail_width(screen);
        let right=screen.right()-9.-if left{0.}else{reserve};
        let edge=screen.left()+9.+if left{reserve}else{0.};
        let mut x=right-46.;
        let mut index=0;
        if self.creative_camera_locked(){
            let rect=Rect::from_min_size(pos2(x,y),Vec2::splat(46.));
            self.creative.bounds.push(rect);
            island(ctx,"creative-locked",rect,false,|ui,r|{
                if icon(ui,r,Icon::Lock,"解除相机锁定",true,20.).clicked(){self.set_camera_lock(false);}
            });
            x-=53.;
        }
        if let Some(shape)=self.drafting.shape(){
            let cell=Rect::from_min_size(pos2(x,y),Vec2::splat(46.));
            self.creative.bounds.push(cell);
            island(ctx,"creative-draft",cell,false,|ui,r|{
                let symbol=match shape{
                    crate::drafting::Shape::Pen=>Icon::PenTool,
                    crate::drafting::Shape::Rectangle=>Icon::Square,
                    crate::drafting::Shape::Arc=>Icon::Spline,
                    crate::drafting::Shape::Line=>Icon::Minus,
                    crate::drafting::Shape::Circle=>Icon::Circle,
                    crate::drafting::Shape::Path=>Icon::PenTool,
                };
                let exit=icon(ui,r,symbol,"结束形状工具",false,21.).clicked();
                close_icon(ui,r);
                if exit{self.drafting_select(None);}
            });
            x-=53.;
        }
        for aux in Aux::ALL{
            if !self.creative_enabled(aux){continue}
            let secondary=if aux==Aux::Clone{Badge::Sample}else{Badge::Magnet};
            let n=match aux{Aux::Space=>3,Aux::Clone=>2,_=>1};
            for badge in [Badge::Close(aux),secondary,Badge::Grid].into_iter().take(n){
                if x<edge{x=right-46.;y+=53.;}
                let cell=Rect::from_min_size(pos2(x,y),Vec2::splat(46.));
                self.creative.bounds.push(cell);
                island(ctx,("creative-badge",index),cell,false,|ui,r|{
                    match badge{
                        Badge::Close(a)=>{
                            let label=format!("关闭{}",a.title());
                            let hit=icon(ui,r,catalog::symbol(a),&label,false,21.);
                            close_icon(ui,r);
                            if hit.clicked(){self.close_aux(a);}
                            else if hit.secondary_clicked(){self.creative.active=Some(a);self.creative_panel(Pane::Parameters);}
                        }
                        Badge::Magnet=>if let Some(s)=&mut self.creative.space
                            &&icon(ui,r,Icon::Magnet,"透视吸附",s.rules.snap,20.).clicked(){s.rules.snap=!s.rules.snap;},
                        Badge::Grid=>if let Some(s)=&mut self.creative.space
                            &&icon(ui,r,Icon::Grid2X2,"显示透视网格",s.grid,20.).clicked(){s.grid=!s.grid;},
                        Badge::Sample=>if icon(ui,r,Icon::Pipette,"选取克隆源",self.clone_pending(),20.).clicked(){
                            self.clone_pick();
                            self.creative.pane=None;
                        },
                    }
                });
                x-=53.;index+=1;
            }
        }
    }
    fn brush_bar(&mut self,ctx:&Context,rect:Rect){
        island(ctx,"creative-ink",rect,false,|ui,r|{
            let pen=self.creative_selection_pen();
            let w=(r.width()-8.)/if pen.is_some(){4.}else{6.};
            let slot=|i:usize|Rect::from_min_size(r.min+vec2(4.+i as f32*w,5.),vec2(w,51.));
            if let Some((size,power,subtract))=pen{
                self.creative.picker=None;
                for (i,(ic,label)) in [(Icon::Brush,"加选"),(Icon::Eraser,"减选")].into_iter().enumerate(){
                    if icon(ui,slot(i),ic,label,subtract==(i==1),23.).clicked(){
                        self.creative.pane=None;
                        self.creative_selection_set_pen(size,power,i==1);
                    }
                }
            }else{
            for (i,(code,ic,label)) in [(259,Icon::Brush,"画笔"),(276,Icon::Blend,"涂抹"),(260,Icon::Eraser,"橡皮")].into_iter().enumerate(){
                let selected=self.tool_id()==code;
                let res=icon(ui,slot(i),ic,label,selected,23.);
                if res.clicked()||res.secondary_clicked(){
                    self.creative.pane=None;
                    if !selected{self.run_command(code);}
                    if res.secondary_clicked(){self.run_command(313);}
                    else if selected{self.run_command(314);}
                }
            }
            let picker=slot(4);
            self.creative.picker=Some(picker);
            self.color_disc(ui,picker,r,ctx.screen_rect(),Mode::Tablet);
            }
            for i in [3,5]{
                let size=i==3;
                let v=self.ink_value(size);
                let cell=slot(if pen.is_some(){if size{2}else{3}}else{i});
                let hit=ui.interact(cell,ui.id().with(("ink-scale",i)),Sense::click_and_drag());
                let dot=cell.center()-vec2(0.,8.);
                if size{
                    ui.painter().circle_filled(dot,(v.sqrt()*1.7).clamp(2.,12.),TEXT);
                }else{
                    ui.painter().circle_filled(dot,10.,C::from_gray((v*230.)as u8));
                    ui.painter().circle_stroke(dot,10.,Stroke::new(1.2,TEXT));
                }
                let label=if !size{format!("{:.0}%",v*100.)}else if v<10.{format!("{v:.1}")}else{format!("{v:.0}")};
                ui.painter().text(cell.center()+vec2(0.,15.),Align2::CENTER_CENTER,label,FontId::proportional(12.),TEXT);
                if hit.clicked(){self.creative_panel(if size{Pane::Size}else{Pane::Power});}
                if hit.drag_started(){self.creative.slide=Some((i,v));}
                if hit.dragged()&&let Some((id,start))=self.creative.slide&&id==i{
                    let d=hit.drag_delta();
                    let amount=(d.x-d.y)/220.;
                    let next=if size{(start.cbrt()+amount*10.).powi(3).clamp(0.1,4096.)}else{(start+amount).clamp(0.,1.)};
                    self.set_ink_value(size,next);
                    self.creative.slide=Some((i,self.ink_value(size)));
                }
                if hit.drag_stopped(){self.creative.slide=None;}
            }
        });
    }
    pub(super) fn ink_value(&self,size:bool)->f32{
        if let Some((diameter,power,_))=self.creative_selection_pen(){
            return if size{diameter}else{power}
        }
        if self.input.extra==Some(275){return self.clone_value(size)}
        if size{self.brush().size}
        else if self.tool==mousedraw_ink::Tool::Smudge{self.brush().smudge_strength}
        else{self.brush().opacity}
    }
    pub(super) fn set_ink_value(&mut self,size:bool,value:f32){
        if let Some((diameter,power,minus))=self.creative_selection_pen(){
            self.creative_selection_set_pen(if size{value}else{diameter},if size{power}else{value},minus);
            return
        }
        if self.input.extra==Some(275){self.set_clone_value(size,value);return}
        if size{self.brush_mut().size=value;}
        else if self.tool==mousedraw_ink::Tool::Smudge{self.brush_mut().smudge_strength=value;}
        else{self.brush_mut().opacity=value;}
    }
    fn precise_control(&mut self,ui:&mut Ui,pane:Pane){
        let size=pane==Pane::Size;
        let mut v=self.ink_value(size)*if size{1.}else{100.};
        if size{
            let range=if self.creative_selection_brush()||self.input.extra==Some(275){1.0..=1200.}else{0.1..=4096.};
            if ui.add(egui::Slider::new(&mut v,range).logarithmic(true).suffix(" px")).changed(){self.set_ink_value(true,v);}
        }else if ui.add(egui::Slider::new(&mut v,0.0..=100.).suffix("%")).changed(){self.set_ink_value(false,v*0.01);}
        ui.label("在浮条上向上或向右拖动可增大数值");
    }
}
