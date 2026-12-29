use super::*;
#[derive(Clone,Copy)]
pub(super) enum Drag{
    Stroke(usize),
    Move{origin:[f64;2],handles:[f64;4]},
    End,
}
fn fraction(ui:&mut Ui,label:&str,v:&mut f64){
    let mut q=*v*100.;
    if slider(ui,label,&mut q,0.,100.,1.){*v=q/100.}
}
fn choice(ui:&mut Ui,label:&str,enabled:bool)->Option<LocalShape>{
    let mut choice=None;
    ui.add_enabled_ui(enabled,|ui|{
        ui.menu_button(label,|ui|{
            for s in LocalShape::ALL{
                if ui.button(s.name()).clicked(){choice=Some(s);ui.close_menu()}
            }
        });
    });
    choice
}
fn part_name(p:&LocalPart,index:usize)->String{
    let sign=match (index,p.op){(0,_)=>"",( _,LocalOp::Add)=>"＋ ",(_,LocalOp::Subtract)=>"－ ",(_,LocalOp::Intersect)=>"∩ "};
    format!("{sign}{}",p.shape.name())
}
impl Panel{
    pub(super) fn reset_selection(&mut self){
        self.mask=0;self.part=0;self.drag=None;self.overlay=false;
        self.curve=None;self.tool=Tool::Pan;self.view=View::Result
    }
    fn edit_mask(&mut self,mask:usize,part:usize){
        self.mask=mask;self.part=part;self.drag=None;self.overlay=true;
        self.view=View::Result;self.tool=Tool::Mask;
    }
    pub(super) fn local(&mut self,ui:&mut Ui,v:&mut Develop){
        self.mask=self.mask.min(v.masks.len().saturating_sub(1));
        let usage=v.mask_usage();
        ui.horizontal_wrapped(|ui|{
            if let Some(s)=choice(ui,"＋ 新建蒙版",v.masks.len()<fx::MAX_LOCAL_MASKS){
                let i=v.masks.len();v.masks.push(LocalMask::new(i,s));self.edit_mask(i,0)
            }
            if !v.masks.is_empty(){ui.checkbox(&mut self.overlay,"显示叠加");}
        });
        if v.masks.is_empty(){
            ui.weak("新建局部蒙版后，可以在预览里拖动渐变、绘制或点取颜色。");
            return
        }
        ui.horizontal_wrapped(|ui|{
            let name=&v.masks[self.mask].name;
            egui::ComboBox::from_id_salt("develop-mask").selected_text(name).width(108.).show_ui(ui,|ui|{
                for (k,m) in v.masks.iter().enumerate(){
                    if ui.selectable_label(k==self.mask,&m.name).clicked(){self.edit_mask(k,0)}
                }
            });
            if ui.add_enabled(v.masks.len()<fx::MAX_LOCAL_MASKS&&usage.0<=fx::MAX_MASK_STROKES/2&&usage.1<=fx::MAX_MASK_POINTS/2,egui::Button::new("复制")).clicked(){
                let mut m=v.masks[self.mask].clone();m.name=format!("蒙版 {}",v.masks.len()+1);
                self.edit_mask(v.masks.len(),0);v.masks.push(m)
            }
            if ui.button("删除").clicked(){v.masks.remove(self.mask);self.edit_mask(self.mask.saturating_sub(1),0)}
        });
        let Some(m)=v.masks.get_mut(self.mask)else{return};
        ui.horizontal_wrapped(|ui|{
            ui.add(egui::TextEdit::singleline(&mut m.name).desired_width(112.).char_limit(64));
            ui.checkbox(&mut m.visible,"启用");ui.checkbox(&mut m.invert,"反相");
        });
        fraction(ui,"数量",&mut m.amount);
        ui.horizontal_wrapped(|ui|{
            for (name,op) in [("添加",LocalOp::Add),("减去",LocalOp::Subtract),("相交",LocalOp::Intersect)]{
                if let Some(shape)=choice(ui,name,m.parts.len()<fx::MAX_PARTS){
                    self.edit_mask(self.mask,m.parts.len());m.parts.push(LocalPart{op,..LocalPart::new(shape)})
                }
            }
        });
        self.part=self.part.min(m.parts.len()-1);
        ui.horizontal_wrapped(|ui|{
            for (i,p) in m.parts.iter().enumerate(){
                if ui.selectable_label(self.part==i,part_name(p,i)).clicked(){self.edit_mask(self.mask,i)}
            }
        });
        ui.horizontal_wrapped(|ui|{
            ui.checkbox(&mut m.parts[self.part].invert,"反相分量");
            if ui.add_enabled(m.parts.len()>1,egui::Button::new("移除分量")).clicked(){
                m.parts.remove(self.part);self.edit_mask(self.mask,self.part.saturating_sub(1));
            }
        });
        let part=&mut m.parts[self.part];
        match part.shape{
            LocalShape::Linear=>{ui.weak("拖出起点和终点。起点覆盖 100%，终点覆盖 0%。");}
            LocalShape::Radial=>{
                fraction(ui,"羽化",&mut part.softness);
                ui.weak("拖出椭圆。可以移动中心或拖动外侧控制点。");
            }
            LocalShape::Luma=>{
                fraction(ui,"下限",&mut part.low);
                fraction(ui,"上限",&mut part.high);
                if part.low>part.high{part.high=part.low}
                fraction(ui,"平滑",&mut part.softness);
            }
            LocalShape::Color=>{
                ui.horizontal(|ui|{
                    ui.color_edit_button_srgb(&mut part.sample);
                    if ui.button("从原稿取色").clicked(){self.tool=Tool::Mask;self.view=View::Result}
                });
                fraction(ui,"范围",&mut part.range);
                fraction(ui,"平滑",&mut part.softness);
            }
            LocalShape::Brush=>{
                ui.horizontal_wrapped(|ui|{
                    ui.selectable_value(&mut self.brush.erase,false,"绘制");
                    ui.selectable_value(&mut self.brush.erase,true,"擦除");
                    if ui.add_enabled(!part.strokes.is_empty(),egui::Button::new("清空")).clicked(){part.strokes.clear()}
                });
                let mut radius=self.brush.radius*100.;
                if slider(ui,"半径 %",&mut radius,0.1,50.,0.1){self.brush.radius=radius*0.01}
                fraction(ui,"羽化",&mut self.brush.softness);fraction(ui,"流量",&mut self.brush.flow);
                ui.weak(format!("{} 笔 · {} 个采样点",usage.0,usage.1));
                if usage.0>=fx::MAX_MASK_STROKES||usage.1>=fx::MAX_MASK_POINTS{ui.colored_label(C::RED,"蒙版采样已达上限");}
            }
        }
        ui.separator();
        ui.horizontal_wrapped(|ui|{
            ui.strong("局部调整");
            if ui.button("重置调整").clicked(){m.light=Light::default()}
        });
        controls::light(ui,&mut m.light);controls::color(ui,&mut m.light);controls::detail(ui,&mut m.light);
    }

    pub(super) fn board(&mut self,ui:&Ui,view:Rect,dst:Rect,reply:egui::Response,v:&mut Develop,sample:Option<&fx::Preview>){
        let (strokes,mut points)=v.mask_usage();
        let Some(part)=v.masks.get_mut(self.mask).and_then(|m|m.parts.get_mut(self.part))else{return};
        let pt=|x:f64,y:f64|pos2(dst.left()+dst.width()*x as f32,dst.top()+dst.height()*y as f32);
        let uv=|p:egui::Pos2|[((p.x-dst.left())/dst.width()).clamp(-1.,2.) as f64,((p.y-dst.top())/dst.height()).clamp(-1.,2.) as f64];
        let painter=ui.painter().with_clip_rect(view.intersect(ui.clip_rect()));
        let accent=C::from_rgb(213,39,61);
        let center=pt(part.x,part.y);let end=pt(part.u,part.v);
        if matches!(part.shape,LocalShape::Linear|LocalShape::Radial){
            let border=Stroke::new(2.7,C::from_black_alpha(150));
            let path=Stroke::new(1.1,C::WHITE);
            if part.shape==LocalShape::Radial{
                for k in [1.,1.-part.softness]{
                    let pts=(0..=96).map(|i|{
                        let (s,c)=(std::f64::consts::TAU*i as f64/96.).sin_cos();
                        pt(part.x+(part.u-part.x)*c*k,part.y+(part.v-part.y)*s*k)
                    }).collect::<Vec<_>>();
                    painter.add(egui::Shape::line(pts.clone(),border));
                    painter.add(egui::Shape::line(pts,path));
                }
            }else if center.distance(end)>0.1{
                let p=(end-center).normalized();let perp=vec2(p.y,-p.x)*view.size().length();
                for loc in [center,end]{painter.line_segment([loc-perp,loc+perp],border);painter.line_segment([loc-perp,loc+perp],path);}
            }
            painter.line_segment([center,end],border);painter.line_segment([center,end],path);
            for (p,r) in [(center,6.),(end,4.5)]{
                painter.circle_filled(p,r+1.5,C::WHITE);painter.circle_filled(p,r,accent);
            }
        }
        if part.shape==LocalShape::Brush&&let Some(pos)=reply.hover_pos(){
            let r=dst.width().min(dst.height())*self.brush.radius as f32;
            painter.circle_stroke(pos,r,Stroke::new(2.5,C::from_black_alpha(156)));
            painter.circle_stroke(pos,r,Stroke::new(1.2,C::WHITE));
        }
        let Some(pos)=reply.interact_pointer_pos()else{return};
        let down=reply.drag_started()||reply.clicked();
        if down{
            let origin=ui.input(|i|i.pointer.press_origin()).unwrap_or(pos);
            let [x,y]=uv(origin);
            if !dst.contains(origin)&&!matches!(part.shape,LocalShape::Linear|LocalShape::Radial){return}
            self.drag=None;
            match part.shape{
                LocalShape::Linear|LocalShape::Radial=>{
                    if origin.distance(center)<13.{
                        self.drag=Some(Drag::Move{origin:[x,y],handles:[part.x,part.y,part.u,part.v]});
                    }else{
                        if origin.distance(end)>=13.{
                            let dx=part.u-part.x;let dy=part.v-part.y;
                            part.x=x;part.y=y;part.u=(x+dx).clamp(-2.,3.);part.v=(y+dy).clamp(-2.,3.);
                        }
                        self.drag=Some(Drag::End);
                    }
                }
                LocalShape::Color=>{
                    if let Some((q,_))=sample.and_then(|s|s.sample([x as f32,y as f32])){part.sample=q}
                }
                LocalShape::Luma=>{
                    if let Some((c,_))=sample.and_then(|s|s.sample([x as f32,y as f32])){
                        let [r,g,b]=c.map(|q|q as f64/255.);
                        let target=0.2126*r+0.7152*g+0.0722*b;
                        let range=(part.high-part.low).max(0.02)*0.5;
                        part.low=(target-range).max(0.);part.high=(target+range).min(1.);
                    }
                }
                LocalShape::Brush if points<fx::MAX_MASK_POINTS&&strokes<fx::MAX_MASK_STROKES=>{
                    let pressure=pressure(ui);
                    let stroke=LocalStroke{points:Arc::new(vec![[x,y,pressure]]),erase:self.brush.erase||ui.input(|i|i.modifiers.alt),..self.brush.clone()};
                    self.drag=Some(Drag::Stroke(part.strokes.len()));
                    part.strokes.push(stroke);points+=1;
                }
                LocalShape::Brush=>{}
            }
        }
        let Some(g)=self.drag else{return};
        if !(reply.dragged()||reply.drag_stopped()){return}
        let [x,y]=uv(pos);
        match g{
            Drag::Move{origin:[a,b],handles:[x0,y0,x1,y1]}=>{
                let dx=(x-a).clamp(-2.-x0.min(x1),3.-x0.max(x1));
                let dy=(y-b).clamp(-2.-y0.min(y1),3.-y0.max(y1));
                part.x=x0+dx;part.y=y0+dy;part.u=x1+dx;part.v=y1+dy;
            }
            Drag::End=>{part.u=x;part.v=y;}
            Drag::Stroke(k)=>{
                let Some(path)=part.strokes.get_mut(k)else{return};
                if points>=fx::MAX_MASK_POINTS{return}
                let p=pressure(ui);
                if path.points.last().is_none_or(|q|pt(q[0],q[1]).distance(pos)>0.35||(q[2]-p).abs()>0.02){
                    Arc::make_mut(&mut path.points).push([x,y,p]);
                }
            }
        }
    }
}
fn pressure(ui:&Ui)->f64{
    ui.input(|i|i.events.iter().rev().find_map(|e|{
        if let egui::Event::Touch{force:Some(p),..}=e&&p.is_finite()&&*p>0.{Some(*p as f64)}else{None}
    })).unwrap_or(1.).clamp(0.,1.)
}
