use super::*;
use motion::{Modifiers,stamp_handles};

#[derive(Clone,Copy)]
struct Screen{origin:Pos2,k:f32}
impl Screen{
    fn at(self,q:Point)->Pos2{self.origin+vec2(q.x as f32,q.y as f32)*self.k}
    fn world(self,p:Pos2)->Point{let q=(p-self.origin)/self.k;Point::new(q.x as f64,q.y as f64)}
}
fn pin(draw:&egui::Painter,p:Pos2,tint:C,selected:bool){
    let r=if selected{5.2}else{3.8};
    draw.circle_filled(p,r+1.1,C::from_black_alpha(112));
    draw.circle_filled(p,r,if selected{tint}else{C::WHITE});
    draw.circle_stroke(p,r,Stroke::new(1.45,if selected{C::WHITE}else{tint}));
}
fn tag(draw:&egui::Painter,p:Pos2,text:String,tint:C){
    let galley=draw.layout_no_wrap(text,FontId::proportional(12.),C::WHITE);
    let r=Rect::from_center_size(p,galley.size()+vec2(11.,6.));
    draw.rect_filled(r,3.,tint);
    draw.galley(r.left_top()+vec2(5.5,3.),galley,C::WHITE);
}
fn ring(draw:&egui::Painter,p:&Plane,uv:Point,radius:f64,view:Screen){
    let Ok(map)=p.transform()else{return};
    let path=(0..=42).filter_map(|i|{
        let (s,c)=(i as f64*std::f64::consts::TAU/42.).sin_cos();
        map.map(uv+p.uv(Point::new(c,s)*radius)).map(|pt|view.at(pt))
    }).collect::<Vec<_>>();
    if path.len()>1{
        draw.add(egui::Shape::line(path.clone(),Stroke::new(2.5,C::from_black_alpha(175))));
        draw.add(egui::Shape::line(path,Stroke::new(1.,C::WHITE)));
    }
}
fn trail(draw:&egui::Painter,p:&Plane,line:&[InkPoint],pen:&Pen,view:Screen,mode:Tool){
    let Ok(map)=p.transform()else{return};
    let [r,g,b]=pen.color;
    let tint=match mode{Tool::Erase=>C::from_white_alpha(143),Tool::Clone=>C::from_rgba_unmultiplied(19,150,122,165),
        _=>C::from_rgba_unmultiplied(r,g,b,(pen.opacity*2.5).clamp(1.,238.)as u8)};
    let mut previous=None;
    let step=line.len().div_ceil(640).max(1);
    for sample in line.iter().step_by(step).chain(line.last()){
        let uv=Point::new(sample.x as f64,sample.y as f64);
        let Some(world)=map.map(uv)else{continue};
        let pt=view.at(world);
        let pressure=if pen.pressure{sample.pressure.clamp(0.12,1.)}else{1.};
        let radius=pen.size.min(1600.)*pressure*0.5;
        let d=p.uv(Point::new(radius as f64,0.));
        let rx=map.map(uv+d).map_or(0.5,|q|view.at(q).distance(pt)).clamp(0.5,500.);
        if let Some(old)=previous{draw.line_segment([old,pt],Stroke::new(rx*2.,tint));}
        else{draw.circle_filled(pt,rx,tint);}
        previous=Some(pt);
    }
}
impl Panel{
    fn overlay(&self,draw:&egui::Painter,view:Screen,pointer:Option<Pos2>){
        let edit=self.gesture.as_ref().map_or(&self.history.edit,|g|&g.edit);
        let book=&edit.scene.book;
        if !self.hidden{
            let mut labels=0;
            let visible=book.items.iter().filter(|p|p.visible).count().max(1);
            for face in book.items.iter().filter(|p|p.visible){
                let Ok(map)=face.transform()else{continue};
                let [r,g,b]=face.tint();
                let color=C::from_rgb(r,g,b);let active=face.id==book.active;
                let strong=if active{color}else{color.gamma_multiply(0.77)};
                let corners=face.points.map(|p|view.at(p));
                if book.show_grid{
                    let limit=if active{132}else{(500/visible).max(9)};
                    for [a,b] in face.grid_lines(limit){
                        draw.line_segment([view.at(a),view.at(b)],Stroke::new(0.9,color.gamma_multiply(if active{0.63}else{0.29})));
                    }
                }
                draw.add(egui::Shape::closed_line(corners.to_vec(),Stroke::new(if active{2.}else{1.25},strong)));
                if book.show_gauges{
                    for (index,mark) in face.gauges.iter().enumerate(){
                        let (Some(a),Some(b))=(map.map(mark.a),map.map(mark.b))else{continue};
                        let [u,v]=[a,b].map(|q|view.at(q));
                        let selected=active&&edit.gauge==Some(index);
                        let color=if selected{C::from_rgb(204,65,72)}else{strong};
                        draw.line_segment([u,v],Stroke::new(3.2,C::from_white_alpha(172)));
                        draw.line_segment([u,v],Stroke::new(1.6,color));
                        if labels<120||selected{
                            labels+=1;
                            let [length,_]=face.measure(mark);
                            tag(draw,u+(v-u)*0.5-vec2(0.,11.),format!("{length:.2} {}",face.unit),color);
                            if self.tool==Tool::Measure&&active{pin(draw,u,color,selected);pin(draw,v,color,selected);}
                        }
                    }
                }
                if active&&!face.locked&&self.tool==Tool::Edit{
                    for i in 0..4{
                        let a=corners[i];let b=corners[(i+1)%4];
                        pin(draw,a,color,self.corner==i);
                        let middle=a+(b-a)*0.5;
                        draw.rect_filled(Rect::from_center_size(middle,vec2(8.,8.)),1.5,color);
                        draw.rect_stroke(Rect::from_center_size(middle,vec2(8.,8.)),1.5,Stroke::new(1.,C::WHITE),egui::StrokeKind::Inside);
                    }
                }
                if let Some((id,area))=&edit.area&&id==&face.id{
                    let polygon=CORNERS.iter().filter_map(|&q|map.map(area.point(q)).map(|p|view.at(p))).collect::<Vec<_>>();
                    if polygon.len()==4{
                        draw.add(egui::Shape::convex_polygon(polygon,C::from_rgba_unmultiplied(241,177,43,45),Stroke::new(1.75,C::from_rgb(226,159,36))));
                    }
                }
                if self.tool==Tool::Clone&&let Some(src)=&self.pen.source&&src.face==face.id
                    &&let Some(q)=map.map(src.from){
                    let pt=view.at(q);
                    draw.circle_stroke(pt,8.,Stroke::new(2.,C::WHITE));
                    draw.line_segment([pt-vec2(11.,0.),pt+vec2(11.,0.)],Stroke::new(1.6,color));
                    draw.line_segment([pt-vec2(0.,11.),pt+vec2(0.,11.)],Stroke::new(1.6,color));
                }
            }
            if let Ok(face)=edit.plane()&&face.visible&&self.tool==Tool::Paste
                &&let Some(t)=edit.selected.and_then(|i|edit.scene.paste(i))
                &&let Some(q)=stamp_handles(face,t,view.k as f64){
                let pts=q.map(|v|view.at(v));
                draw.add(egui::Shape::closed_line(pts[..4].to_vec(),Stroke::new(1.5,C::WHITE)));
                let center=pts[0]+(pts[1]-pts[0])*0.5;
                draw.line_segment([center,pts[4]],Stroke::new(1.,C::WHITE));
                for (i,v) in pts.into_iter().enumerate(){pin(draw,v,C::from_rgb(177,40,64),i==4);}
            }
        }
        if !self.pending.is_empty(){
            let red=C::from_rgb(188,42,74);
            let mut pts=self.pending.iter().map(|&q|view.at(q)).collect::<Vec<_>>();
            for &v in &pts{pin(draw,v,red,true)}
            if let Some(p)=pointer{pts.push(p);}
            if pts.len()>=2{draw.add(egui::Shape::line(pts,Stroke::new(1.7,red)));}
        }
        if let Some(lines)=self.gesture.as_ref().and_then(Gesture::traces){
            for (id,line) in lines{
                if let Some(p)=book.items.iter().find(|v|v.id==id){trail(draw,p,line,&self.pen,view,self.tool);}
            }
        }else if self.busy()&&self.tool.ink()&&let Some(last)=edit.scene.art.last()&&let Item::Paint(t)=&last.item
            &&let Some(p)=book.items.iter().find(|v|v.id==last.plane&&v.visible){
            trail(draw,p,&t.samples,&self.pen,view,self.tool)
        }
        if self.tool.ink()&&let Some((face,uv))=pointer.and_then(|v|book.hit(view.world(v))){ring(draw,face,uv,self.pen.size as f64*0.5,view);}
    }
    fn input(&mut self,d:&Desk,ui:&Ui,view:Screen,clip:Rect,modifiers:Modifiers){
        if self.blocked()||self.frame==Some(d.frame_count){return}
        self.frame=Some(d.frame_count);
        let active=ui.is_enabled()&&!ui.ctx().memory(|m|m.any_popup_open());
        let mut dispatch=|at:Pos2,p:Pointer|{
            if p.phase==Phase::Down&&(!active||!clip.contains(at)){return}
            if let Err(e)=self.packet(d,at,view.world(at),p,modifiers){self.warning=e;}
        };
        for &p in &d.input.palette_packets{
            let at=pos2(p.x,p.y)/d.ppp.max(0.01);
            dispatch(at,p);
        }
        if d.input.palette_packets.is_empty(){
            let (pressed,released,down,at,delta)=ui.input(|i|(i.pointer.primary_pressed(),i.pointer.primary_released(),
                i.pointer.primary_down(),i.pointer.interact_pos(),i.pointer.delta()));
            if let Some(pos)=at{
                let raw=|phase|Pointer{id:u64::MAX,source:Source::Mouse,phase,x:pos.x,y:pos.y,pressure:1.,
                    buttons:1,time_us:(d.now*1e6)as u64,tilt_x:0.,tilt_y:0.,azimuth:0.};
                if pressed{dispatch(pos,raw(Phase::Down))}
                if released{dispatch(pos,raw(Phase::Up))}
                else if down&&!pressed&&delta!=Vec2::ZERO{dispatch(pos,raw(Phase::Move))}
            }
        }
    }
    pub(super) fn board(&mut self,ui:&mut Ui,d:&Desk,rect:Rect){
        let colors=Chrome::from_visuals(ui.visuals());
        let response=ui.interact(rect,"plane-view".into(),Sense::click_and_drag());
        let draw=ui.painter().with_clip_rect(rect);
        draw.rect_filled(rect,5.,colors.mist);
        let [w,h]=self.size.map(|n|n as f32);
        let fit=((rect.width()-27.)/w).min((rect.height()-27.)/h).max(1e-6);
        let mods=ui.input(|i|Modifiers{shift:i.modifiers.shift,ctrl:i.modifiers.ctrl||i.modifiers.command,alt:i.modifiers.alt,hand:i.key_down(Key::Space)});
        let pointer=ui.input(|i|i.pointer.hover_pos()).filter(|p|rect.contains(*p));
        if response.hovered(){
            ui.ctx().set_cursor_icon(if self.tool==Tool::Hand||mods.hand{egui::CursorIcon::Grab}
                else if matches!(self.tool,Tool::Edit|Tool::Paste){egui::CursorIcon::Move}else{egui::CursorIcon::Crosshair});
            let factor=ui.input(|i|(i.smooth_scroll_delta.y*0.0025).exp()*i.zoom_delta());
            if factor!=1.&&self.gesture.is_none()&&let Some(pt)=pointer{
                let old=self.zoom;self.zoom=(old*factor).clamp(0.15,32.);
                self.pan+=(pt-rect.center()-self.pan)*(1.-self.zoom/old);
            }
        }
        self.scale=fit*self.zoom;
        let dims=vec2(w,h)*self.scale;
        let limit=(dims+rect.size())*0.48;self.pan=self.pan.max(-limit).min(limit);
        let image=Rect::from_center_size(rect.center()+self.pan,dims);
        let view=Screen{origin:image.min,k:self.scale};
        self.input(d,ui,view,rect,mods);
        let peek=ui.input(|i|i.key_down(Key::X)&&!i.modifiers.command&&!i.modifiers.ctrl)&&!ui.ctx().wants_keyboard_input();
        let texture=if peek{self.original.as_ref().or(self.preview.as_ref())}else{self.preview.as_ref()};
        if let Some(texture)=texture{
            let border=image.intersect(rect);
            if border.is_positive()&&d.editor.doc().paper.is_none_or(|p|p[3]<65535){
                let mut x=border.left();let mut column=0;
                while x<border.right(){
                    let mut y=border.top();
                    let mut row=0;
                    while y<border.bottom(){
                        let gray=if (row+column)%2==0{192}else{215};
                        draw.rect_filled(cell(x,y,12.,12.).intersect(border),0.,C::from_gray(gray));
                        row+=1;y+=12.;
                    }
                    x+=12.;column+=1;
                }
            }
            draw.image(texture.id(),image,Rect::from_min_max(Pos2::ZERO,pos2(1.,1.)),C::WHITE);
            draw.rect_stroke(image,0.,Stroke::new(1.,colors.edge),egui::StrokeKind::Outside);
        }else{
            draw.text(rect.center(),Align2::CENTER_CENTER,"正在准备预览",FontId::proportional(13.),colors.sub);
        }
        if !peek{self.overlay(&draw,view,pointer);}
    }
}
