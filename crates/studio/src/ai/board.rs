//! Independent workbench. Desktop has a fixed candidate rail, the image
//! and a property inspector. Narrow displays can open each one separately.
use super::*;
use super::files::{In,Out};
use previews::Media;
use crate::widgets::icon;
use mousedraw_refine_output::Format;

fn region(ui:&mut Ui,r:Rect,key:&str,bg:Color32,margin:f32,body:impl FnOnce(&mut Ui)){
    if !r.is_positive(){return;}
    ui.painter().rect_filled(r,0,bg);
    let mut pane=ui.new_child(egui::UiBuilder::new().id_salt(key).max_rect(r.shrink(margin))
        .layout(egui::Layout::top_down(egui::Align::Min)));
    pane.set_clip_rect(ui.clip_rect().intersect(r));
    theme(&mut pane);
    body(&mut pane);
}
fn body(ui:&mut Ui,r:Rect,body:impl FnOnce(&mut Ui)){
    let mut top=ui.new_child(egui::UiBuilder::new().max_rect(r).layout(egui::Layout::left_to_right(egui::Align::Center)));
    top.set_clip_rect(ui.clip_rect().intersect(r));
    body(&mut top);
}

impl Room{
    pub(super) fn independent(&mut self,d:&mut Desk,b:&mut Book,ctx:&Context){
        let size=ctx.screen_rect().size();
        let wide=size.x>=918.;
        let rail=if self.show_strip&&size.x>=742.{if wide{148.}else{120.}}else{0.};
        let side=if wide{(size.x*0.27).clamp(340.,386.)}else{0.};
        let top=if size.y>450.{50.}else{39.};
        if self.page==Page::Generate&&b.project.board.is_none(){self.page=Page::Boxes;}
        egui::CentralPanel::default().frame(egui::Frame::new().fill(BACK)).show(ctx,|ui|{
            let screen=ui.max_rect();
            if self.blocked(){ui.disable();}
            let mut bar=screen;
            bar.max.y=bar.min.y+top;
            let mut center=screen;
            center.min.y=bar.bottom()+1.;center.min.x+=rail;center.max.x-=side;
            let left=Rect::from_min_max(pos2(screen.left(),center.top()),center.left_bottom());
            let right=Rect::from_min_max(center.right_top(),screen.right_bottom());
            self.bounds=None;
            region(ui,bar,"workbench-head",PANEL,6.,|ui|{
                body(ui,ui.max_rect(),|ui|{
                    if icon(ui,Icon::ChevronLeft,"返回绘画",false,29.).clicked(){
                        self.regions.cancel(Some(b));self.board_mode(false);self.collapse=true;
                    }
                    if !wide{
                        if ui.button(if self.drawer{"收起面板"}else{"细化框"}).clicked(){self.drawer=!self.drawer;}
                        if ui.button("候选").clicked(){
                            if size.x<742.{self.drawer=true;self.page=Page::Boxes;}
                            else{self.show_strip=!self.show_strip;}
                        }
                    }
                    egui::ScrollArea::horizontal().id_salt("workbench-head-scroll").show(ui,|ui|{
                        ui.horizontal_centered(|ui|{
                            ui.label(RichText::new(self.service_name(b)).color(PINK).strong());
                            if size.x>1170.{ui.label(d.projects.current.title.chars().take(14).collect::<String>());}
                            if ui.button("底图").clicked(){self.page=Page::Export;self.drawer=!wide;}
                            ui.menu_button(RichText::new("生成").strong().color(PINK),|ui|{
                                for (title,all,queue)in [("生成当前框",false,false),("当前框加入队列",false,true),("全部启用框加入队列",true,true)]{
                                    if ui.button(title).clicked(){self.submit(d,b,all,queue,None);self.drawer=!wide;ui.close_menu();}
                                }
                            });
                            for (label,page)in [("队列",Page::Queue),("历史",Page::History)]{
                                if ui.selectable_label(self.page==page,label).clicked(){self.page=page;self.drawer=!wide;}
                            }
                            if ui.button("涂改").clicked(){self.begin_mix(d,b,false);}
                            if ui.button("栅格化").clicked(){self.page=Page::Export;self.drawer=!wide;}
                            if ui.button("密钥与服务").clicked(){self.services.dialog=true;}
                            if ui.button(if b.saving(){"正在保存"}else if b.clean(){"保存工程"}else{"保存草稿"}).clicked(){
                                b.due=d.now;self.save_after=true;
                            }
                        });
                    });
                });
            });
            if !self.full{return;}
            if rail>0.{
                region(ui,left,"workbench-versions",CARD,9.,|ui|self.strip(d,b,ui));
            }
            region(ui,center,"workbench-scene",BACK,8.,|ui|{
                let region=ui.max_rect();let mut tools=region;tools.max.y=tools.min.y+34.;
                ui.painter().rect_filled(tools,4,CARD);
                body(ui,tools.shrink2(vec2(4.,1.)),|ui|{
                    egui::ScrollArea::horizontal().id_salt("workbench-tools").show(ui,|ui|{
                        ui.horizontal_centered(|ui|{
                            if size.x>=742.&&ui.selectable_label(self.show_strip,"候选栏").clicked(){self.show_strip=!self.show_strip;}
                            if self.scene.loading(){ui.spinner();}
                            else if let Some(board)=&b.project.board{
                                small(ui,format!("{}×{} · {} 框",board.size[0],board.size[1],board.boxes.len()));
                            }
                            for (redo,sym,name)in [(false,Icon::Undo2,"撤销"),(true,Icon::Redo2,"重做")]{
                                if ui.add_enabled_ui(b.can_step(redo),|ui|icon(ui,sym,name,false,26.).clicked()).inner{b.step(redo,d.now);}
                            }
                            if let Some(v)=b.view.as_mut(){
                                if icon(ui,Icon::Minus,"缩小",false,24.).clicked(){let p=v.rect.center();v.gesture(p,p,0.8,0.);}
                                if ui.small_button(format!("{:.0}%",v.zoom*d.ppp*100.)).on_hover_text("适合窗口").clicked(){v.fit();}
                                if icon(ui,Icon::Plus,"放大",false,24.).clicked(){let p=v.rect.center();v.gesture(p,p,1.25,0.);}
                            }
                            if ui.selectable_label(self.scene.compare,"对比").clicked(){self.scene.compare();}
                            ui.toggle_value(&mut self.regions.seams,"显示接缝");
                            if ui.selectable_label(self.regions.create,"＋ 新增框").clicked(){
                                self.regions.hidden=false;self.regions.create=true;self.regions.edit=true;
                            }
                            if ui.toggle_value(&mut self.regions.hidden,"隐藏框线").changed(){self.regions.edit=false;}
                        });
                    });
                });
                let canvas=Rect::from_min_max(tools.left_bottom()+vec2(0.,9.),region.max);
                if b.project.board.is_none()||b.view.is_none(){
                    body(ui,canvas,|ui|{
                        ui.vertical_centered(|ui|{
                            ui.add_space((canvas.height()*0.29).max(4.));
                            ui.heading("细化超分");
                            small(ui,"选择一张底图，或使用当前画稿");
                            ui.add_space(7.);
                            self.base_buttons(d,b,ui);
                        });
                    });
                }else{
                    let view=b.view.as_mut().unwrap();
                    view.layout(canvas);
                    let v=*view;
                    let corners=v.corners(Pos2::ZERO,v.size.to_pos2());
                    let p=ui.painter().with_clip_rect(canvas);
                    p.add(egui::Shape::convex_polygon(corners.to_vec(),Color32::WHITE,Stroke::new(0.8,EDGE)));
                    if let Err(e)=self.scene.live(d,b){self.error=e;}
                    self.scene.draw(d,ui,&v);
                    self.regions.paint(ui,b,true,&v);
                    if self.scene.compare{
                        let x=v.size.x*self.scene.split;
                        let a=v.screen(pos2(x,0.));let z=v.screen(pos2(x,v.size.y));
                        p.line_segment([a,z],Stroke::new(3.,Color32::from_black_alpha(128)));
                        p.line_segment([a,z],Stroke::new(1.,Color32::WHITE));
                        p.circle_filled(a.lerp(z,0.5),6.,PINK);
                    }
                    if self.regions.create||!self.scene.error.is_empty(){
                        let msg=if self.scene.error.is_empty(){"用笔或鼠标拖出精修框，手指平移画面"}else{&self.scene.error};
                        let text=p.layout_no_wrap(msg.into(),egui::FontId::proportional(13.),Color32::WHITE);
                        let r=Rect::from_center_size(canvas.center_bottom()-vec2(0.,22.),text.size()+vec2(18.,9.));
                        p.rect_filled(r,5,PANEL);p.galley(r.min+vec2(9.,4.),text,Color32::WHITE);
                    }
                }
            });
            if wide{region(ui,right,"workbench-inspector",CARD,11.,|ui|self.inspector(d,b,ui));}
        });
        if self.full&&!wide&&self.drawer{
            let screen=ctx.screen_rect();
            let w=(screen.width()-16.).clamp(194.,394.);
            let h=(screen.height()-top-15.).max(104.);
            let pane=egui::Area::new("board-props".into()).movable(false)
                .fixed_pos(pos2(screen.right()-w-6.,screen.top()+top+5.)).show(ctx,|ui|{
                    if self.blocked(){ui.disable();}
                    egui::Frame::new().corner_radius(9).stroke(Stroke::new(1.,EDGE)).inner_margin(10).fill(PANEL).show(ui,|ui|{
                        ui.set_width(w-22.);ui.set_height(h-22.);theme(ui);self.inspector(d,b,ui);
                    });
                });
            self.bounds=Some(pane.response.rect);
        }
    }
    fn inspector(&mut self,d:&mut Desk,b:&mut Book,ui:&mut Ui){
        ui.horizontal(|ui|{
            ui.strong("细化超分");
            if self.jobs.running(){ui.spinner();}
            else{small(ui,self.status(b));}
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                if !self.full||self.drawer{
                    if icon(ui,Icon::X,"收起属性",false,24.).clicked(){self.drawer=false;}
                }
                if icon(ui,Icon::Settings,"服务设置",false,24.).clicked(){self.services.dialog=true;}
            });
        });
        let stage=match self.page{
            Page::Export if b.project.board.is_none()=>0,
            Page::Export=>4,
            Page::Generate if self.subpage==2=>2,
            Page::Boxes if b.project.board.is_none()=>0,
            Page::Boxes if self.regions.create||b.frame(true).is_none()=>1,
            _=>3,
        };
        ui.separator();
        ui.horizontal(|ui|{
            let w=(ui.available_width()-20.)/5.;
            ui.spacing_mut().item_spacing.x=4.;
            for (i,label)in ["选底图","放置框","提示词","精修","导出"].into_iter().enumerate(){
                if nav(ui,stage==i,label,w){
                    self.page=match i{0|4=>Page::Export,2=>Page::Generate,_=>Page::Boxes};
                    self.subpage=if i==2{2}else{0};
                    self.regions.cancel(Some(b));
                    self.regions.edit=i==1;
                    if i==1{self.regions.create=true;self.regions.hidden=false;}
                    if i==0&&b.project.board.is_some(){
                        let r=self.files.open(d,b,true,In::Base);self.tell(r);
                    }
                }
            }
        });
        self.sidebar(d,b,ui,ui.available_height());
    }
    fn base_buttons(&mut self,d:&mut Desk,b:&Book,ui:&mut Ui){
        if ui.button("选取底图").clicked(){let r=self.files.open(d,b,true,In::Base);self.tell(r);}
        if ui.button("从绘画取底图").clicked(){let r=self.files.drawing(d,b,false);self.tell(r);}
        if ui.button("打开工作台文件").clicked(){let r=self.files.open(d,b,true,In::Board);self.tell(r);}
    }
    pub(super) fn begin_mix(&mut self,d:&Desk,b:&Book,protect:bool){
        let current=self.scene.source().cloned();
        let r=self.mixer.begin(d,b,protect,current);
        self.tell(r);
    }
    fn strip(&mut self,d:&Desk,b:&mut Book,ui:&mut Ui){
        ui.horizontal(|ui|{
            let mut all=self.all_candidates;
            ui.spacing_mut().item_spacing.x=2.;
            ui.spacing_mut().button_padding.x=2.;
            let width=((ui.available_width()-3.)*0.5).floor();
            if nav(ui,!all,"当前框",width){all=false;}
            if nav(ui,all,"全部框",width){all=true;}
            self.all_candidates=all;
        });
        ui.vertical_centered(|ui|{
            ui.strong("候选结果");
            if let Some(f)=b.frame(true){small(ui,&f.name);}
            if ui.selectable_label(self.scene.compare,"对比").clicked(){self.scene.compare();}
            if ui.button("再生成一次").clicked(){self.submit(d,b,false,false,None);}
            if ui.button("混合画笔").clicked(){self.begin_mix(d,b,false);}
            if ui.button("高清处理").clicked(){self.page=Page::Quality;self.drawer=true;}
        });
        ui.separator();
        self.candidates(d,b,ui,ui.available_height());
    }
    pub(super) fn candidates(&mut self,d:&Desk,b:&mut Book,ui:&mut Ui,h:f32){
        let mut action=None;
        let mut enlarge=None;
        let mut items=Vec::new();
        let current=b.selected[1];
        for (i,f)in b.frames(true).iter().enumerate(){
            if i!=current&&!self.all_candidates{continue;}
            items.push((i,None));
            items.extend((0..f.candidates.len()).map(|j|(i,Some(j))));
        }
        if items.is_empty(){small(ui,"还没有精修框");return;}
        let extent=(ui.available_width()-11.).clamp(46.,124.);
        let height=extent*0.76+26.;
        egui::ScrollArea::vertical().id_salt(("candidates",current,self.all_candidates)).max_height(h.max(56.)).show_rows(ui,height,items.len(),|ui,rows|{
            for index in rows{
                let (i,j)=items[index];
                let f=&b.frames(true)[i];
                let selected=i==current&&if let Some(j)=j{f.current().is_some_and(|c|c.id==f.candidates[j].id)}else{!f.result};
                let name=match j{None=>"原图".to_owned(),Some(j)=>format!("V{}",j+1)};
                let title=if self.all_candidates{format!("{} · {name}",f.name)}else{name};
                let bytes=j.map(|k|f.candidates[k].data.clone()).or_else(||b.board().ok()?.source.clone());
                let (r,res)=ui.allocate_exact_size(vec2(ui.available_width(),height),egui::Sense::click());
                ui.painter().rect_filled(r,4,if selected{Color32::from_rgb(83,45,56)}else{PANEL});
                if selected{ui.painter().rect_stroke(r,4,Stroke::new(1.,PINK),egui::StrokeKind::Inside);}
                if let Some(data)=bytes{
                    let image=Rect::from_min_max(r.min+vec2(4.,4.),r.max-vec2(4.,24.));
                    self.images.draw(d,ui,image,Media::Data(data.clone()));
                    if res.double_clicked(){enlarge=Some((title.clone(),data));}
                }
                ui.painter().with_clip_rect(ui.clip_rect().intersect(r)).text(r.left_bottom()+vec2(7.,-12.),egui::Align2::LEFT_CENTER,title,egui::FontId::proportional(12.),Color32::WHITE);
                if res.clicked(){action=Some((i,j.map(|k|f.candidates[k].id.clone())));}
            }
        });
        if let Some((i,id))=action{
            b.select(true,i);
            if b.frame(true).and_then(Frame::current).map(|c|&c.id)!=id.as_ref(){
                b.remember();
                if let Err(e)=b.frame_mut(true).unwrap().select(id.as_deref()){self.error=e;}
                else{b.invalidate();b.touch(d.now);}
            }
        }
        if let Some(item)=enlarge{self.preview=Some(item);}
    }
    pub(super) fn export(&mut self,d:&mut Desk,b:&mut Book,ui:&mut Ui){
        card(ui,"工作台与底图",|ui|{
            ui.horizontal_wrapped(|ui|self.base_buttons(d,b,ui));
            if b.project.board.is_some(){
                if ui.button("另存独立工作台").clicked(){let r=self.files.save(d,b,true,Out::Board);self.tell(r);}
                if ui.button("保存当前工程").clicked(){b.due=d.now;self.save_after=true;}
            }
        });
        if b.project.board.is_none(){return;}
        card(ui,"栅格化到绘画",|ui|{
            small(ui,"保留工作台，生成的新绘画图层可以撤销。");
            ui.horizontal_wrapped(|ui|{
                for (label,individual)in [("完整合成图",false),("当前框图层",true)]{
                    if ui.button(label).clicked(){let res=self.files.rasterize(d,b,individual);self.tell(res);}
                }
            });
        });
        card(ui,"导出",|ui|{
            let names=["PNG · 完整画面","PNG · 仅精修层","PNG · 底图","PNG · 当前框","原始候选","PSD · 分层","PSB · 分层","MDS · 工程"];
            let i=&mut self.export_format;
            egui::ComboBox::from_id_salt("refine-output").selected_text(names[*i]).width(ui.available_width()).show_ui(ui,|ui|{
                for (index,n)in names.iter().enumerate(){ui.selectable_value(i,index,*n);}
            });
            if matches!(*i,5|6){
                ui.checkbox(&mut self.all_versions,"包含全部候选");
                ui.checkbox(&mut self.show_guides,"输出可关闭的区域标签");
            }
            if primary(ui,"选择文件位置",!self.files.busy()).clicked(){
                let id=b.frame(true).map(|v|v.id.clone()).unwrap_or_default();
                let all=self.all_versions;let guides=self.show_guides;
                let format=match *i{
                    1=>Format::Overlay,2=>Format::Base,3=>Format::Crop(id),4=>Format::Candidate(id),
                    5=>Format::Psd{all,guides},6=>Format::Psb{all,guides},7=>Format::Mds,_=>Format::Composite
                };
                let r=self.files.save(d,b,true,Out::File(format));self.tell(r);
            }
        });
    }
}
