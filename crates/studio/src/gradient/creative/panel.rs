use super::*;
use egui::{ColorImage,Order,TextureHandle,TextureOptions};
use mousedraw_canvas::tiles::TilesToken;

const BASE:C=C::from_rgb(39,40,43);
const CHIP:C=C::from_rgb(57,59,64);
const WHITE:C=C::from_rgb(236,238,242);
pub(super) const BLUE:C=C::from_rgb(98,183,255);

struct Thumb{key:TilesToken,size:[u32;2],image:TextureHandle}
#[derive(Default)]
pub(super)struct Textures(VecDeque<Thumb>);
impl Textures{
    fn thumb(&mut self,ui:&Ui,p:&Pattern,r:Rect){
        if p.width==0||p.height==0{return;}
        let size=[p.width,p.height];
        let thumb=if let Some(i)=self.0.iter().position(|t|t.size==size&&t.key.matches(&p.pixels)){
            self.0.remove(i).unwrap()
        }else{
            const SIDE:usize=42;
            let mut image=ColorImage::new([SIDE;2],C::TRANSPARENT);
            for j in 0..SIDE{
                let y=((2*j+1)*p.height as usize/(SIDE*2)).min(p.height as usize-1);
                for i in 0..SIDE{
                    let x=((2*i+1)*p.width as usize/(SIDE*2)).min(p.width as usize-1);
                    let [r,g,b,a]=rgba8(p.pixels.pixel(x as u32,y as u32));
                    let base=if (i/6+j/6)%2==0{188_u32}else{236};
                    let blend=|c:u8|((u32::from(c)*u32::from(a)+base*(255-u32::from(a))+127)/255)as u8;
                    image.pixels[j*SIDE+i]=C::from_rgb(blend(r),blend(g),blend(b));
                }
            }
            Thumb{key:p.pixels.token(),size,image:ui.ctx().load_texture("fill-sample",image,TextureOptions::LINEAR)}
        };
        ui.painter().image(thumb.image.id(),r,Rect::from_min_max(Pos2::ZERO,pos2(1.,1.)),C::WHITE);
        if self.0.len()>=48{self.0.pop_back();}
        self.0.push_front(thumb);
    }
}

pub(super) fn layout(view:Rect)->(Rect,f32){
    let s=(view.width()/720.).min(view.height()/450.).clamp(0.86,1.7)
        .min(((view.width()-12.)/234.).max(0.55));
    let center=view.center_top()+vec2(0.,33.5*s);
    (Rect::from_center_size(center,vec2(234.,35.)*s),s)
}
fn area(ctx:&Context,id:&str,r:Rect,f:impl FnOnce(&mut Ui,Rect)){
    egui::Area::new(egui::Id::new(id)).movable(false).fixed_pos(r.min).order(Order::Foreground)
        .show(ctx,|ui|{
            ui.spacing_mut().item_spacing=Vec2::ZERO;
            let (r,_)=ui.allocate_exact_size(r.size(),Sense::hover());
            ui.painter().rect_filled(r,7.,BASE);
            f(ui,r);
        });
}
fn hit(ui:&Ui,r:Rect,tip:&str,active:bool)->Response{
    let response=ui.interact(r,ui.id().with(tip),Sense::click());
    if active||response.hovered()||response.is_pointer_button_down_on(){
        let color=if active{C::from_rgb(54,81,107)}else{CHIP};
        ui.painter().rect_filled(r.shrink(1.),4.,color);
    }
    response.on_hover_text(tip)
}
fn icon(style:Style)->Icon{
    match style{Style::Solid=>Icon::PaintBucket,Style::Linear=>Icon::Blend,Style::Radial=>Icon::Circle,
        Style::Angle=>Icon::RotateCw,Style::Pattern=>Icon::Grid2X2}
}
fn button(ui:&Ui,r:Rect,tip:&str,icon:Icon,active:bool,s:f32)->Response{
    let response=hit(ui,r,tip,active);
    glyph(ui,r,icon,15.*s,if active{BLUE}else{WHITE});
    response
}
fn switch(popup:&mut Popup,which:Popup){
    *popup=if *popup==which{Popup::None}else{which};
}

impl Sheet{
    pub(super)fn panel(&mut self,d:&mut Desk,ctx:&Context)->Action{
        let view=d.view.rect.intersect(ctx.screen_rect());
        if !view.is_positive()||self.committing{return Action::None;}
        let (r,s)=layout(view);
        let style=self.model.style;
        let mut undo=None;
        let mut action=Action::None;
        let before=self.model.clone();
        area(ctx,"fill-floating-controls",r,|ui,bar|{
            let row=bar.shrink2(vec2(4.,3.)*s);
            let mode=Rect::from_min_size(row.min,vec2(83.*s,row.height()));
            ui.painter().rect_filled(mode,5.,CHIP);
            if hit(ui,mode,"填充方式",false).clicked(){switch(&mut self.popup,Popup::Styles);}
            let glyph_at=|x|Rect::from_center_size(mode.left_center()+vec2(x*s,0.),Vec2::splat(22.*s));
            glyph(ui,glyph_at(13.),icon(style),15.*s,WHITE);
            ui.painter().text(mode.center(),Align2::CENTER_CENTER,style.label(),FontId::proportional(12.5*s),WHITE);
            glyph(ui,glyph_at(70.),Icon::ChevronDown,13.*s,WHITE);
            let width=(row.right()-mode.right())/5.;
            let item=|i:f32,w:f32|Rect::from_min_size(pos2(mode.right()+width*i,row.top()),vec2(width*w,row.height()));
            let m=&mut self.model;
            if style.gradient(){
                if button(ui,item(0.,1.),"镜像",Icon::FlipHorizontal2,m.mirror,s).clicked(){m.mirror=!m.mirror;}
                if button(ui,item(1.,1.),"反向",Icon::ArrowLeftRight,m.reverse,s).clicked(){m.reverse=!m.reverse;}
            }else if style==Style::Pattern{
                if button(ui,item(0.,1.),"切换方向",Icon::FlipVertical2,m.flip,s).clicked(){m.flip=!m.flip;}
                let tile=item(1.,2.);
                if hit(ui,tile,"切换图案",false).clicked(){
                    d.load_patterns();
                    switch(&mut self.popup,Popup::Patterns);
                }
                if let Some(image)=&m.pattern{
                    self.textures.thumb(ui,image,Rect::from_center_size(tile.center(),vec2(43.,23.)*s));
                }
            }else{
                let chip=item(0.,2.);
                if hit(ui,chip,"填充颜色",false).clicked(){switch(&mut self.popup,Popup::Colors(None));}
                ui.painter().rect_filled(chip.shrink2(vec2(5.,4.)*s),4.,rgb(m.solid));
            }
            if style!=Style::Pattern{
                let response=button(ui,item(2.,1.),"撤销，长按重做",Icon::Undo2,false,s);
                if response.clicked(){undo=Some(false);}
                else if response.secondary_clicked()||response.long_touched(){undo=Some(true);}
            }
            if button(ui,item(3.,1.),"新建可编辑的填充图层",Icon::Layers,m.layer,s).clicked(){m.layer=!m.layer;}
            if button(ui,item(4.,1.),"确认填充",Icon::Check,false,s).clicked(){action=Action::Apply;}
        });
        if let Some(redo)=undo{
            self.history(redo);ctx.request_repaint();return Action::None;
        }
        match self.popup{
            Popup::None=>{}
            Popup::Styles=>{
                let menu=Rect::from_min_size(r.min+vec2(4.*s,0.),vec2(55.,148.)*s);
                area(ctx,"fill-modes",menu,|ui,r|{
                    let step=r.height()/5.;
                    for (i,candidate) in Style::ALL.into_iter().enumerate(){
                        let cell=Rect::from_min_size(r.min+vec2(0.,step*i as f32),vec2(r.width(),step));
                        if hit(ui,cell,candidate.label(),candidate==style).clicked(){
                            self.model.select(candidate);
                            self.popup=Popup::None;
                        }
                        let ink=if candidate==style{BLUE}else{WHITE};
                        glyph(ui,Rect::from_center_size(cell.left_center()+vec2(11.*s,0.),Vec2::splat(16.*s)),
                            icon(candidate),13.*s,ink);
                        ui.painter().text(cell.left_center()+vec2(23.*s,0.),Align2::LEFT_CENTER,
                            candidate.label(),FontId::proportional(11.5*s),ink);
                    }
                });
            }
            Popup::Patterns=>self.pattern_panel(d,ctx,r,s),
            Popup::Colors(index)=>self.stop_panel(d,ctx,r,index),
        }
        if self.model!=before{
            if matches!(self.popup,Popup::Colors(_))&&ctx.input(|i|i.pointer.any_down()){
                self.editing.get_or_insert(before);
                self.queued=true;
            }else{
                let baseline=self.editing.take().unwrap_or(before);
                self.changed(baseline);
            }
            ctx.request_repaint();
        }else if !ctx.input(|i|i.pointer.any_down())&&let Some(baseline)=self.editing.take(){
            self.changed(baseline);
        }
        let warning=if !self.warning.is_empty(){Some(self.warning.as_str())}
            else if !d.gradient.overlay.error.is_empty(){Some(d.gradient.overlay.error.as_str())}
            else if !self.model.placed{Some("拖动设定填充方向")}else{None};
        if let Some(note)=warning.filter(|_|self.popup==Popup::None){
            let width=(note.chars().count()as f32*13.+46.).min(view.width()-8.);
            let rect=Rect::from_center_size(r.center_bottom()+vec2(0.,23.),vec2(width.max(50.),32.));
            area(ctx,"fill-notice",rect,|ui,r|{
                ui.painter_at(r.shrink2(vec2(14.,0.))).text(r.center()-vec2(10.,0.),Align2::CENTER_CENTER,
                    note,FontId::proportional(12.),WHITE);
                if button(ui,Rect::from_min_size(r.right_top()-vec2(30.,0.),vec2(30.,32.)),
                    "取消填充",Icon::X,false,1.).clicked(){action=Action::Cancel;}
            });
        }
        action
    }

    fn pattern_panel(&mut self,d:&Desk,ctx:&Context,bar:Rect,s:f32){
        let samples=crate::patterns::builtins();
        let cloud=cloud::cloud();
        let data=d.patterns.list();
        let count=1+samples.len()+data.len();
        let width=(316.*s).min(d.view.rect.width()-12.).max(90.);
        let height=(285.*s).min(d.view.rect.bottom()-bar.bottom()-16.).max(54.);
        let rect=Rect::from_center_size(bar.center_bottom()+vec2(0.,height*0.5+5.),vec2(width,height));
        let cols=((width/(62.*s)).floor()as usize).max(1);
        let step=(width-12.)/cols as f32;
        area(ctx,"fill-tile-list",rect,|ui,r|{
            let mut body=ui.new_child(egui::UiBuilder::new().max_rect(r.shrink(6.)));
            body.set_clip_rect(r.shrink(6.));
            egui::ScrollArea::vertical().max_height(height-12.)
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                .show_rows(&mut body,step,count.div_ceil(cols),|ui,rows|{
                    for row in rows{
                        let (line,_)=ui.allocate_exact_size(vec2(width-12.,step),Sense::hover());
                        for col in 0..cols{
                            let index=row*cols+col;
                            if index>=count{break;}
                            let p=if index==0{cloud.as_ref()}
                                else if index<=samples.len(){&samples[index-1]}
                                else{&data[index-samples.len()-1]};
                            let cell=Rect::from_min_size(line.min+vec2(col as f32*step,0.),Vec2::splat(step));
                            let active=self.model.pattern.as_ref().is_some_and(|q|q.pixels.token().matches(&p.pixels));
                            let hit=ui.interact(cell,ui.id().with(index),Sense::click()).on_hover_text(&p.name);
                            if hit.hovered()||active{ui.painter().rect_filled(cell.shrink(1.),4.,if active{BLUE}else{CHIP});}
                            let img=Rect::from_center_size(cell.center()-vec2(0.,7.),Vec2::splat(step-22.));
                            self.textures.thumb(ui,p,img);
                            let name=p.name.chars().take(5).collect::<String>();
                            ui.painter_at(cell).text(cell.center_bottom()-vec2(0.,2.),Align2::CENTER_BOTTOM,
                                name,FontId::proportional(10.5*s),if active{BASE}else{WHITE});
                            if hit.clicked(){
                                self.model.pattern=Some(Arc::new(p.clone()));
                                self.popup=Popup::None;
                            }
                        }
                    }
                });
        });
    }

    fn stop_panel(&mut self,d:&Desk,ctx:&Context,bar:Rect,index:Option<usize>){
        let m=&mut self.model;
        if index.is_some_and(|i|i>=m.ramp.colors.len()){self.popup=Popup::None;return;}
        let mut value=index.map_or(m.solid,|i|m.ramp.colors[i].value());
        let old=value;
        let t=index.map_or(0.5,|i|m.ramp.colors[i].stop.at);
        let u=(if m.reverse{1.-t}else{t})as f32;
        let at=d.view.screen(display(m.a)).lerp(d.view.screen(display(m.b)),u);
        let frame=d.view.rect;
        let size=vec2(244_f32.min(frame.width()-8.).max(136.),if index.is_some(){199.}else{161.});
        let above=at.y-size.y-28.;
        let top=if above>bar.bottom()+4.{above}else{at.y+28.};
        let x=(at.x-size.x*0.5).clamp(frame.left()+3.,(frame.right()-size.x-3.).max(frame.left()+3.));
        let y=top.min(frame.bottom()-size.y-4.).max(bar.bottom()+4.);
        let mut close=false;
        let mut remove=false;
        area(ctx,"fill-color-pin",Rect::from_min_size(pos2(x,y),size),|ui,r|{
            let mut inner=ui.new_child(egui::UiBuilder::new().max_rect(r.shrink(9.)));
            let ui=&mut inner;
            ui.spacing_mut().item_spacing=vec2(5.,6.);
            ui.spacing_mut().interact_size.y=26.;
            ui.visuals_mut().override_text_color=Some(WHITE);
            ui.horizontal(|ui|{
                ui.label(if index.is_none(){"填充颜色"}else{"色标颜色"});
                let mut chip=small(value);
                if ui.color_edit_button_srgb(&mut chip).changed(){value=wide(chip);}
                if ui.button("前").on_hover_text("前景色").clicked(){value=wide(d.color);}
                if ui.button("后").on_hover_text("背景色").clicked(){value=wide(d.background);}
                if ui.small_button("✓").clicked(){close=true;}
            });
            ui.horizontal(|ui|{
                for (channel,name) in value.iter_mut().zip(["R","G","B"]){
                    ui.add(egui::DragValue::new(channel).speed(114.).range(0..=65535).prefix(name));
                }
            });
            let width=ui.available_width();
            if index.is_some(){
                let alpha=m.ramp.opacity.iter().position(|a|(a.stop.at-t).abs()<1e-6);
                let current=alpha.map_or_else(||m.ramp.sampler().ok().map_or(65535,|v|v.color(t)[3]),
                    |k|(m.ramp.opacity[k].opacity*65535.).round()as u16);
                let mut word=current;
                controls::opacity(ui,"色标透明度",&mut word,width);
                if word!=current{
                    let slot=alpha.or_else(||Track::Alpha.insert(m.stops(),t,None,d).ok().map(|n|n.i));
                    if let Some(k)=slot{
                        let r=m.stops();r.transparency=true;r.opacity[k].opacity=word as f64/65535.;
                    }
                }
            }
            controls::opacity(ui,"不透明度",&mut m.opacity,width);
            ui.horizontal(|ui|{
                if index.is_some()&&ui.add_enabled(m.ramp.colors.len()>1,egui::Button::new("删除色标")).clicked(){remove=true;}
                if ui.button("确定").clicked(){close=true;}
            });
        });
        if value!=old{
            if let Some(i)=index{m.stops().colors[i].set(value);}else{m.solid=value;}
        }
        if remove&&let Some(i)=index{
            let mut node=Track::Color.node(i);
            node.remove(m.stops());
            close=true;
        }
        if close{self.popup=Popup::None;}
    }
}
