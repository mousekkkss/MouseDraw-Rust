use super::*;
use egui::Painter;
use mousedraw_rulers::{Guide,Handle};

fn text(p:&Painter,spot:Pos2,value:&str){
    let galley=p.layout_no_wrap(value.to_owned(),FontId::proportional(12.5),TEXT);
    let size=galley.size()+vec2(18.,11.);
    let point=(spot-size*0.5).min(p.clip_rect().max-size).max(p.clip_rect().min);
    p.rect_filled(Rect::from_min_size(point,size),8.,C::from_black_alpha(196));
    p.galley(point+vec2(9.,5.),galley,TEXT);
}
fn axis(p:&Painter,v:&View,at:Pos2,angle:f32,ray:bool,stroke:Stroke,dash:bool){
    let dir=Vec2::angled(angle);
    let b=guides::Bounds::new(Point::ZERO,doc(v.size.to_pos2()));
    let Some([a,z])=guides::clip(doc(at),doc(dir.to_pos2()),b)else{return};
    let from=v.screen(if ray{at}else{super::at(a)});
    let to=v.screen(super::at(z));
    let length=to.distance(from);
    if dash&&length>0.1{
        let step=(length/160.).max(10.);
        let unit=(to-from)/length;
        for i in 0..=(length/step).floor()as usize{
            let start=from+unit*(step*i as f32);
            p.line_segment([start,start+unit*start.distance(to).min(step*0.48)],stroke);
        }
    }else{p.line_segment([from,to],stroke);}
}
fn symmetry(p:&Painter,v:&View,sym:Symmetry,prefs:&crate::guides::Preferences,inking:bool){
    if sym==Symmetry::None||!prefs.symmetry_axis{return}
    let start=origin(v,prefs);
    let angle=prefs.angle.to_radians();
    let alpha=if inking{108}else{201};
    let solid=C::from_rgba_unmultiplied(90,92,223,alpha);
    let base=sym.base();
    if matches!(base,Symmetry::Radial(_)){
        let (_,span,mirror,clip)=sym.detail();
        let total=sym.count();
        let step=TAU*span/total as f32;
        for i in 0..total+u8::from(span<1.){
            let reflected=mirror&&i%2!=0;
            let tone=if reflected{C::from_rgba_unmultiplied(206,69,135,alpha)}else{solid};
            axis(p,v,start,angle+step*i as f32,true,Stroke::new(if i==0{1.8}else{1.05},tone),reflected);
        }
        if clip&&!inking{
            let mut poly=vec![v.screen(start)];
            for n in 0..=24{
                let dir=Vec2::angled(angle+step*n as f32/24.);
                poly.push(v.screen(start+dir*(79./v.zoom)));
            }
            p.add(Shape::convex_polygon(poly,C::from_rgba_unmultiplied(106,126,237,48),Stroke::NONE));
        }
    }else{
        for s in [Symmetry::X,Symmetry::Y]{
            if base==Symmetry::XY||base==s{
                axis(p,v,start,angle+if s==Symmetry::X{FRAC_PI_2}else{0.},false,Stroke::new(1.45,solid),false)
            }
        }
    }
}
impl Desk{
    pub(crate) fn creative_overlay(&mut self,ui:&Ui){
        self.view.locked=self.creative_camera_locked();
        if self.creative_selecting()||self.creative_filling(){
            self.creative.handles.clear();
            return
        }
        let v=self.view;
        if !v.rect.is_positive()||self.geometry.active(){return}
        let creative=self.creative_active();
        if !creative&&!self.tracing.active(){return}
        let p=ui.painter_at(v.rect);
        if creative{
            self.creative.switch(self.projects.current.key,self.editor.doc().dimensions());
            self.creative.handles.clear();
            if let Some(space)=&mut self.creative.space{space.draw(&p,&v);}
            self.trajectory(&p);
            self.draw_clone_anchor(&p);
            let busy=self.input.contact.is_some();
            symmetry(&p,&v,self.shell.options.symmetry,self.aids.preferences(),busy);
            if !busy&&!self.focus&&!self.aids.modal()&&self.creative.pane.is_none(){
                self.grips(&p);
                self.handle_feedback(&p);
            }
        }
        if self.tracing.active(){self.trace_overlay(&p,&v);}
    }
    fn handle_feedback(&self,p:&Painter){
        let Some(d)=&self.creative.drag else{return};
        let precise=self.creative.space.as_ref().is_some_and(|s|s.fine)&&d.point.is_some();
        let at=d.current+vec2(0.,-51.);
        let value=match d.kind{
            handles::Target::Move=>{
                let q=origin(&self.view,self.aids.preferences());
                format!("X {:.1}    Y {:.1}",q.x,q.y)
            }
            handles::Target::Rotate=>format!("{:.1}°",self.aids.preferences().angle),
            handles::Target::Lock=>"松开锁定".into(),
            handles::Target::Pitch=>self.creative.space.as_ref().map_or(String::new(),|s|format!("间距 {:.1} px",s.rule().spacing)),
            handles::Target::Node(i)=>self.creative.space.as_ref().map_or(String::new(),|s|{
                let q=s.rule().points[i];
                format!("{}   {:.1}, {:.1}",s.rule().kind.labels()[i],q.x,q.y)
            }),
        };
        text(p,at,&value);
        if precise{
            let center=(at+vec2(0.,-78.)).max(p.clip_rect().min+Vec2::splat(53.)).min(p.clip_rect().max-Vec2::splat(53.));
            let rect=Rect::from_center_size(center,Vec2::splat(100.));
            p.rect(rect,16.,BASE,Stroke::new(1.5,TEXT),StrokeKind::Inside);
            let lens=p.with_clip_rect(rect.shrink(5.));
            let point=self.creative.handles.iter().find(|k|k.which==d.kind).map_or(d.current,|g|g.anchor);
            if let Some(space)=self.creative.space.as_ref(){
                let location=doc(self.view.document(point));
                for dir in space.rule().directions(location).into_iter().flatten(){
                    let delta=(self.view.screen(super::at(location+dir))-point).normalized()*64.;
                    lens.line_segment([center-delta,center+delta],Stroke::new(1.,FOCUS));
                }
            }
            for i in -4..=4{
                let t=i as f32*10.;
                let height=if i==0{10.}else{5.};
                lens.vline(center.x+t,rect.bottom()-height-5.0..=rect.bottom()-5.,Stroke::new(1.,SUB));
                lens.hline(rect.left()+5.0..=rect.left()+height+5.,center.y+t,Stroke::new(1.,SUB));
            }
            lens.circle_stroke(center,6.,Stroke::new(1.5,RED));
            lens.text(rect.right_top()+vec2(-8.,7.),Align2::RIGHT_TOP,"5×",FontId::proportional(12.),TEXT);
        }
    }
    fn trace_overlay(&self,p:&Painter,v:&View){
        let trace=self.input.trace.as_ref();
        let active=trace.is_some()||self.input.contact.is_some();
        let c=if active{C::from_rgba_unmultiplied(37,142,236,97)}else{BLUE};
        let stroke=Stroke::new(if active{1.05}else{1.65},c);
        let pt=|q|from_pair(v,q);
        if let Some(g)=self.tracing.guide(){
            let center=pt(g.center());
            match g{
                Guide::Line(r)=>{
                    let (a,b)=(pt(r.start),pt(r.end));
                    let extension=(b-a).normalized()*v.rect.size().length();
                    p.line_segment([a-extension,b+extension],Stroke::new(1.,c.gamma_multiply(0.44)));
                    p.line_segment([a,b],stroke);
                }
                Guide::Ellipse(e)=>{
                    let count=((e.major*v.zoom).sqrt()*8.).clamp(56.,346.)as usize;
                    p.add(Shape::closed_line((0..count).map(|i|pt(e.at(TAU*i as f32/count as f32))).collect(),stroke));
                    for a in [0.,FRAC_PI_2]{
                        p.line_segment([pt(e.at(a)),pt(e.at(a+PI))],Stroke::new(1.,c.gamma_multiply(0.52)));
                    }
                    // Diagonal directions are measured in canvas space.
                    // Ellipse parameter angles would skew with flatness.
                    let diagonal=std::f32::consts::SQRT_2*e.minor/(1.+(e.minor/e.major).powi(2)).sqrt();
                    for turn in [-PI*0.25,PI*0.25]{
                        let dir=Vec2::angled(e.angle+turn)*diagonal;
                        let a=pos2(e.center[0],e.center[1]);
                        p.line_segment([v.screen(a-dir),v.screen(a+dir)],Stroke::new(1.,c.gamma_multiply(0.39)));
                    }
                }
            }
            if !active&&!self.focus{
                for k in self.tracing.handles(self.ruler_viewport()){
                    let anchor=pt(k.anchor);let spot=pt(k.at);
                    if spot.distance(anchor)>2.{p.line_segment([spot,anchor],Stroke::new(1.,c));}
                    let icon=match k.handle{
                        Handle::Center=>Icon::Move,
                        Handle::Rotate=>Icon::RotateCw,
                        Handle::Flatten=>Icon::ChevronsDown,
                        Handle::Scale=>Icon::Maximize,
                        Handle::LineStart|Handle::LineEnd=>Icon::Plus,
                    };
                    let on=self.tracing.moving()==Some(k.handle);
                    let radius=if on{16.}else{14.};
                    for extra in [3.,1.]{
                        p.circle_filled(spot+vec2(0.,1.2),radius+extra,C::from_black_alpha(20));
                    }
                    let outline=if on{BLUE}else{C::from_black_alpha(61)};
                    p.circle(spot,radius,C::WHITE,Stroke::new(if on{1.75}else{0.8},outline));
                    p.text(spot,Align2::CENTER_CENTER,char::from(icon),FontId::new(15.,egui::FontFamily::Name("lucide".into())),if on{BLUE}else{C::from_gray(28)});
                }
                if self.tracing.adjusting(){
                    let mark=if self.tracing.snapped_angle().is_some(){"吸附  "}else{""};
                    text(p,center+vec2(0.,-36.),&format!("{mark}{:.1}°",g.angle().to_degrees()));
                }
            }
        }else if self.tracing.awaiting_axis()&&!self.focus{
            let name=if self.tracing.settings().tool==Axis::Ellipse{"拖动设定椭圆长轴"}else{"拖动设定直尺方向"};
            text(p,v.rect.center_bottom()+vec2(0.,-42.),name);
        }
        if let Some(tr)=trace{
            let last=tr.last();
            let tip=v.screen(pos2(last.x,last.y));
            if tr.paused(){p.circle_stroke(tip,7.,Stroke::new(1.4,RED));}
            if let Some(cursor)=tr.cursor(){
                let pointer=pt(cursor.pointer);
                let nib=pt(cursor.tip);
                let radius=cursor.radius*v.zoom;
                let ink=if tr.paused(){RED}else{BLUE};
                p.circle_stroke(pointer,radius,Stroke::new(1.2,ink.gamma_multiply(0.83)));
                p.line_segment([pointer,nib],Stroke::new(if cursor.rubber_band{1.6}else{1.},ink));
                p.circle(nib,3.,ink,Stroke::new(1.,TEXT));
            }
        }
    }
}
