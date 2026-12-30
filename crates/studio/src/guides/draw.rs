use super::*;
use egui::{Painter,Shape};

pub(super) fn color(value:[u8;3])->C{C::from_rgb(value[0],value[1],value[2])}
fn ink(s:&str)->C{color(core::rgb(s).unwrap_or([18,201,228]))}
fn visible(v:&View)->Bounds{
    let r=v.rect;
    bounds(Rect::from_points(&[r.min,r.right_top(),r.max,r.left_bottom()].map(|p|v.document(p))))
}
pub(super) fn number(n:f64)->String{
    let text=format!("{n:.3}");
    let text=text.trim_end_matches('0').trim_end_matches('.');
    if text=="-0"{"0".into()}else{text.to_string()}
}
fn scale_step(n:f64)->f64{
    let base=10f64.powf(n.log10().floor());
    [1.,2.,5.,10.].into_iter().map(|f|f*base).find(|&s|s>=n).unwrap_or(n)
}
fn ticks(ui:&Ui,v:&View,g:&Book,dpi:f64,scaled:bool){
    let r=v.rect;
    let origin=r.min-vec2(20.,20.);
    let c=widgets::color(ui);
    let p=ui.painter_at(Rect::from_min_max(origin,r.max));
    p.rect_filled(Rect::from_min_max(origin,r.min),0.,c.field);
    p.text(origin+vec2(10.,10.),Align2::CENTER_CENTER,g.unit.suffix(),FontId::proportional(10.),c.text);
    for top in [true,false]{
        let axis=input::scale_axis(v,top);
        let end=if top{r.right_top()}else{r.left_bottom()};
        let lo=axis.coord(point(v.document(r.min))-g.origin);
        let hi=axis.coord(point(v.document(end))-g.origin);
        let delta=hi-lo;
        if delta.abs()<1e-10{continue;}
        let dir=if top{vec2(1.,0.)}else{vec2(0.,1.)};
        let normal=vec2(dir.y,dir.x);
        let len=end.distance(r.min)as f64;
        let body=Rect::from_min_max(r.min-normal*20.,end);
        let painter=ui.painter_at(body);
        painter.rect_filled(body,0.,c.sheet);
        painter.line_segment([r.min-normal*0.5,end-normal*0.5],Stroke::new(1.,c.edge));
        let factor=g.unit.pixels(dpi,axis.coord(point(v.size.to_pos2())));
        let major=if scaled{
            let grid=g.grid.clone().unwrap_or_default();
            let unit=grid.pitch(axis);
            (46.*delta.abs()/len/unit).ceil().max(1.)*unit
        }else{scale_step(53.*delta.abs()/len/factor)*factor};
        let step=major/10.;
        let first=(lo.min(hi)/step).ceil()as i64;
        let last=(lo.max(hi)/step).floor()as i64;
        for i in first..=last.min(first.saturating_add(4096)){
            let n=i as f64*step;
            let at=r.min+dir*(((n-lo)*len/delta)as f32);
            let size=if i%10==0{10.}else if i%5==0{6.}else{3.};
            painter.line_segment([at-normal,at-normal*size],Stroke::new(1.,c.sub));
            if i%10==0{
                let text=number(n/factor);
                if top{
                    painter.text(at+vec2(2.,-18.),Align2::LEFT_TOP,text,FontId::proportional(10.),c.text);
                }else{
                    let galley=painter.layout_no_wrap(text,FontId::proportional(10.),c.text);
                    let shape=egui::epaint::TextShape::new(at+vec2(-18.,-2.),galley,c.text).with_angle(-std::f32::consts::FRAC_PI_2);
                    painter.add(shape);
                }
            }
        }
        if let Some(pt)=ui.input(|i|i.pointer.hover_pos())&&r.contains(pt){
            let at=r.min+dir*(pt-r.min).dot(dir);
            painter.line_segment([at,at-normal*19.],Stroke::new(1.5,c.accent));
        }
    }
}
fn segment(p:&Painter,points:[Pos2;2],s:Stroke,style:Style){
    if style==Style::Solid{p.line_segment(points,s);return;}
    let dir=points[1]-points[0];let len=dir.length();
    if len<0.1||!len.is_finite(){return;}
    let step=(len/192.).max(9.);
    let u=dir/len;
    for i in 0..=(len/step).floor()as usize{
        let at=points[0]+u*(step*i as f32);
        match style{
            Style::Dashed=>{p.line_segment([at,at+u*(step*0.56).min(at.distance(points[1]))],s);}
            _=>{p.circle_filled(at,0.92,s.color);}
        }
    }
}
pub(super) fn grid(p:&Painter,v:&View,g:&Book,b:Bounds,pixels:bool){
    let fallback=Grid::default();
    let grid=g.grid.as_ref().unwrap_or(&fallback);
    let base=if pixels{C::from_black_alpha(72)}else{ink(&grid.color).gamma_multiply(grid.alpha as f32)};
    for axis in [Axis::X,Axis::Y]{
        let pitch=if pixels{1.}else{grid.pitch(axis)};
        let origin=if pixels{0.}else{axis.coord(g.origin)};
        let lo=axis.coord(b.min);let hi=axis.coord(b.max);
        let unit=if pixels{1.}else{grid.divisions as f64};
        let step=if pitch>=pixel(v)*5.{1.}else{unit*(pixel(v)*5./pitch/unit).ceil()};
        let start=((lo-origin)/(pitch*step)).ceil();
        let count=((hi-lo)/(pitch*step)).ceil().clamp(0.,1536.)as usize;
        for i in 0..=count{
            let n=(start+i as f64)*step;
            let at=origin+n*pitch;
            if at<lo||at>hi{continue;}
            let c=if n%unit==0.{base}else{base.gamma_multiply(0.5)};
            let u=axis.vector();
            let [a,z]=[b.min,b.max].map(|pt|screen(v,pt+u*(at-axis.coord(pt))));
            segment(p,[a,z],Stroke::new(1.,c),if pixels{Style::Solid}else{grid.style});
        }
    }
}
pub(super) fn guides(p:&Painter,v:&View,b:Bounds,g:&Book,selected:Option<usize>,remove:bool){
    for (i,line) in g.items.iter().enumerate(){
        let Some(path)=line.segment(b)else{continue;};
        let active=selected==Some(i);
        let c=if active&&remove{C::from_rgb(236,65,87)}else{ink(&line.color)};
        let style=if line.locked&&g.items.len()<=48{Style::Dashed}else{Style::Solid};
        segment(p,path.map(|q|screen(v,q)),Stroke::new(if active{2.}else{1.},c),style);
    }
}
pub(super) fn rulers(p:&Painter,v:&View,b:Bounds,rs:&Rulers,layer:Option<&str>){
    if !rs.visible{return;}
    for r in &rs.items{
        if !r.visible||layer.is_some_and(|l|!r.belongs_to(l)){continue;}
        let c=ink(&r.color).gamma_multiply(rs.opacity as f32);
        let path=r.drawing(b,pixel(v));
        let minor=Stroke::new(1.,c.gamma_multiply(0.39));
        for pair in path.grid{p.line_segment(pair.map(|q|screen(v,q)),minor);}
        let width=if r.id==rs.active{1.45}else{1.};
        for line in path.strokes{
            if line.len()==2{p.line_segment([screen(v,line[0]),screen(v,line[1])],Stroke::new(width,c));}
            else if line.len()>2{p.add(Shape::line(line.into_iter().map(|q|screen(v,q)).collect(),Stroke::new(width,c)));}
        }
    }
}
pub(super) fn center(v:&View,pr:&Preferences)->Point{
    let [x,y]=pr.symmetry_origin.unwrap_or([0.5;2]);
    Point::from([v.size.x*x,v.size.y*y])
}
pub(super) fn symmetry(p:&Painter,v:&View,b:Bounds,pr:&Preferences,mode:Symmetry){
    if !pr.symmetry_axis||mode==Symmetry::None{return;}
    let origin=center(v,pr);
    let c=C::from_rgba_unmultiplied(39,140,247,174);
    let start=pr.angle.to_radians()as f64;
    let base=mode.base();
    let (_,span,mirror,_)=mode.detail();
    let count=match base{Symmetry::XY=>2,Symmetry::Radial(_)=>mode.count(),_=>1};
    let radial=matches!(base,Symmetry::Radial(_));
    for i in 0..count+u8::from(radial&&span<1.){
        let step=if radial{std::f64::consts::TAU*f64::from(span)/count as f64}else{std::f64::consts::FRAC_PI_2};
        let angle=start+step*(i+u8::from(base==Symmetry::X))as f64;
        let dir=Point::from_angle(angle);
        if let Some([mut a,z])=core::clip(origin,dir,b){
            if radial{
                if (z-origin).dot(dir)<0.{continue;}
                if (a-origin).dot(dir)<0.{a=origin;}
            }
            segment(p,[screen(v,a),screen(v,z)],Stroke::new(1.2,c),if mirror&&i%2==1{Style::Dots}else{Style::Dashed});
        }
    }
    p.circle_stroke(screen(v,origin),5.,Stroke::new(1.4,c));
}
pub(super) fn badge(p:&Painter,at:Pos2,label:&str,c:C){
    let text=p.layout_no_wrap(label.to_string(),FontId::proportional(12.),c);
    let size=text.size()+vec2(12.,6.);let clip=p.clip_rect();
    let min=(at+vec2(8.,8.)).min(clip.max-size).max(clip.min);
    let box_=Rect::from_min_size(min,size);
    p.rect_filled(box_,4.,C::from_black_alpha(202));
    p.galley(min+vec2(6.,3.),text,c);
}
fn hints(p:&Painter,v:&View,hit:&Hit,c:C){
    let stroke=Stroke::new(1.3,c);
    if let Some([a,b])=hit.diagonal&&let Some(pair)=core::clip(a,b-a,visible(v)){
        p.line_segment(pair.map(|q|screen(v,q)),stroke);
    }
    for h in hit.rails.iter().flatten(){
        let margin=(20.*pixel(v)-(h.hi-h.lo)*0.5).max(0.);
        let path=[h.lo-margin,h.hi+margin].map(|u|screen(v,h.axis.vector()*h.at+h.axis.other().vector()*u));
        p.line_segment(path,stroke);
        let label=if let Some(n)=h.measure{format!("{}  {} px",h.kind.title(),number(n))}else{h.kind.title().into()};
        badge(p,path[0].lerp(path[1],0.5),&label,C::WHITE);
    }
}
impl Desk{
    pub fn guides(&self,ui:&Ui){
        let v=&self.view;
        if !v.rect.is_positive(){return;}
        let state=self.aids.display();
        let (pref,sym)=self.aids.dialog.as_ref().map_or((&self.aids.prefs,self.shell.options.symmetry),|d|(&d.prefs,d.symmetry));
        let book=&state.guides;
        if self.rulers{ticks(ui,v,book,self.editor.doc().dpi as f64,pref.scaled);}
        let pixels=pref.pixel_grid&&v.zoom>=6.;
        let show_lines=(pref.show||self.aids.drag.is_some())&&!book.items.is_empty();
        if !show_lines&&!self.grid&&!pixels&&state.rulers.items.is_empty()&&sym==Symmetry::None&&self.aids.align.is_none(){return;}
        let p=ui.painter_at(v.rect);
        let scene=visible(v);
        let size=point(v.size.to_pos2());
        let low=pos(scene.min).max(Pos2::ZERO);let high=pos(scene.max).min(v.size.to_pos2());
        if low.x<high.x&&low.y<high.y{
            let paper=Bounds::new(point(low),point(high));
            if self.grid{grid(&p,v,book,paper,false);}
            if pixels{grid(&p,v,book,paper,true);}
            if !self.creative_active()||self.aids.modal(){symmetry(&p,v,Bounds::new(Point::ZERO,size),pref,sym);}
        }
        let drag=self.aids.drag.as_ref();
        if show_lines{guides(&p,v,scene,book,drag.and_then(|d|d.index),drag.is_some_and(|d|d.remove));}
        if self.creative_space().is_none()||self.aids.modal(){rulers(&p,v,scene,&state.rulers,Some(&self.aids.layer));}
        if let Some((hit,_))=&self.aids.align{hints(&p,v,hit,color(pref.indicator));}
        if let Some(d)=drag{
            let text=if d.remove{"松开移除".into()}else if let Some(i)=d.index{
                let l=&book.items[i];
                let scale=book.unit.pixels(self.editor.doc().dpi as f64,l.axis.coord(size));
                format!("{} {}",number((l.at-l.normal().dot(book.origin))/scale),book.unit.suffix())
            }else{format!("原点  {}，{}",number(book.origin.x),number(book.origin.y))};
            badge(&p,screen(v,d.at),&text,C::WHITE);
        }
    }
}
