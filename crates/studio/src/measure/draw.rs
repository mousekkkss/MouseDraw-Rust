use super::*;
use egui::{Painter,Shape,StrokeKind};
const NAVY:C=C::from_rgb(23,43,61);
const CYAN:C=C::from_rgb(128,235,255);
const GOLD:C=C::from_rgb(254,211,107);
pub(super) fn badge(p:&Painter,at:Pos2,text:&str,fg:C){
    let label=p.layout_no_wrap(text.into(),FontId::proportional(12.),fg);
    let size=label.size()+vec2(14.,7.);let bounds=p.clip_rect().shrink(3.);
    let lo=(at-size*0.5).max(bounds.min).min(bounds.max-size);
    p.rect(Rect::from_min_size(lo,size),4.,C::from_rgba_unmultiplied(22,34,50,234),Stroke::new(1.,C::from_white_alpha(110)),StrokeKind::Inside);
    p.galley(lo+vec2(7.,3.5),label,fg);
}
fn node(p:&Painter,q:Pos2,main:bool){
    p.circle(q,if main{5.}else{4.},if main{GOLD}else{C::WHITE},Stroke::new(1.4,NAVY));
    for u in [vec2(8.,0.),vec2(0.,8.)]{p.line_segment([q-u,q+u],Stroke::new(0.9,NAVY));}
}
fn line(p:&Painter,v:&View,l:Line,s:&Scale){
    let metric=l.read(s);
    let map=|q|v.screen(pos(q));
    let a=map(l.a);let b=map(l.b);
    let draw=|end:Pos2,text:String,side:f32|{
        if !Rect::from_two_pos(a,end).expand(3.).intersects(v.rect){return;}
        p.line_segment([a,end],Stroke::new(3.3,NAVY));
        p.line_segment([a,end],Stroke::new(1.5,CYAN));
        let u=(end-a).normalized();
        let label=a.lerp(end,0.5)+vec2(-u.y,u.x)*(side*20.);
        badge(p,label,&text,C::WHITE);
    };
    let label=if l.c.is_some(){format!("D1  {} {}",number(metric.length),s.unit)}
        else{format!("{} {}    {}°",number(metric.length),s.unit,number(metric.angle))};
    draw(b,label,-1.);
    if let Some(c)=l.c.map(map){
        draw(c,format!("D2  {} {}",number(metric.second.unwrap_or_default()),s.unit),1.);
        let first=(b-a).angle();
        let amount=((c-a).angle()-first+std::f32::consts::PI).rem_euclid(std::f32::consts::TAU)-std::f32::consts::PI;
        let radius=(a.distance(b).min(a.distance(c))*0.41).clamp(8.,48.);
        let at=|t:f32|Vec2::angled(first+amount*t);
        let path=(0..=36).map(|i|a+at(i as f32/36.)*radius).collect::<Vec<_>>();
        p.add(Shape::line(path.clone(),Stroke::new(3.,NAVY)));p.add(Shape::line(path,Stroke::new(1.6,GOLD)));
        if v.rect.contains(a){badge(p,a+at(0.5)*(radius+22.),&format!("{}°",number(metric.angle)),GOLD);}
        node(p,c,false);
    }
    node(p,b,false);node(p,a,l.c.is_some());
}
fn notes(p:&Painter,v:&View,book:&Book,focus:Focus){
    for (i,n) in book.notes.iter().enumerate(){
        let q=v.screen(pos(n.at));
        if !v.rect.expand(18.).contains(q){continue;}
        let c=ink(rgb(&n.color).unwrap_or([255,208,71]));
        let rect=Rect::from_center_size(q,vec2(20.,18.));
        p.rect(rect,3.,c,Stroke::new(if focus.note==Some(i){2.4}else{1.},if focus.note==Some(i){C::from_rgb(175,42,68)}else{NAVY}),StrokeKind::Outside);
        p.add(Shape::convex_polygon(vec![q+vec2(4.,9.),q+vec2(4.,3.),q+vec2(10.,3.)],C::from_white_alpha(195),Stroke::NONE));
        for y in [-3.,1.]{p.line_segment([q+vec2(-5.,y),q+vec2(if y>0.{2.}else{6.},y)],Stroke::new(1.3,NAVY));}
        if n.open&&focus.note==Some(i){
            let text=if n.title.trim().is_empty(){n.text.lines().next().unwrap_or_default()}else{&n.title};
            if !text.is_empty(){badge(p,q+vec2(0.,-24.),&text.chars().take(38).collect::<String>(),c);}
        }
    }
}
fn counts(p:&Painter,v:&View,b:&Book,focus:Focus){
    let mut labels=0;
    let active=b.active_index();
    let dense=b.count()>1800;
    let cols=(v.rect.width()/9.).ceil().clamp(1.,2048.)as usize;
    let rows=(v.rect.height()/9.).ceil().clamp(1.,2048.)as usize;
    let mut occupied=if dense{vec![false;cols*rows]}else{vec![]};
    for (g,group) in b.groups.iter().enumerate().filter(|(_,v)|v.visible){
        let c=ink(rgb(&group.color).unwrap_or([237,52,90]));
        let r=group.size as f32;
        let font=FontId::proportional(group.label as f32);
        for (i,pt) in group.points.iter().enumerate(){
            let q=v.screen(pos(*pt));
            if !v.rect.expand(r).contains(q){continue;}
            let selected=active==g&&focus.count==Some(i);
            if dense&&!selected{
                let cell=(q-v.rect.min)/9.;
                let index=(cell.x as usize).min(cols-1)+(cell.y as usize).min(rows-1)*cols;
                if occupied[index]{continue;}occupied[index]=true;
            }
            p.circle(q,r,c,Stroke::new(1.1,C::WHITE));
            if selected{p.circle_stroke(q,r+4.,Stroke::new(1.5,NAVY));}
            if !selected&&labels>=980{continue;}
            let label=(i+1).to_string();
            let at=q+vec2(r+2.,-r);
            p.text(at+vec2(0.9,1.),Align2::LEFT_BOTTOM,&label,font.clone(),C::from_black_alpha(206));
            p.text(at,Align2::LEFT_BOTTOM,label,font.clone(),if selected{GOLD}else{c});
            labels+=1;
        }
    }
}
fn samples(p:&Painter,v:&View,b:&Book,focus:Focus,values:&[Color]){
    for (i,s) in b.samples.iter().enumerate(){
        let at=v.screen(pos(s.at));
        if !v.rect.expand(18.).contains(at){continue;}
        let selected=focus.spot==Some(i);
        let c=if selected{GOLD}else{C::WHITE};
        for (width,color) in [(3.,NAVY),(1.,c)]{
            p.circle_stroke(at,6.,Stroke::new(width,color));
            for u in [vec2(10.,0.),vec2(0.,10.)]{p.line_segment([at-u,at+u],Stroke::new(width,color));}
        }
        let text=if selected&&let Some(px)=values.get(i){
            let [r,g,b,_]=rgba8(*px);format!("{}  {}",i+1,hex([r,g,b]))
        }else{(i+1).to_string()};
        badge(p,at+vec2(if selected{47.}else{16.},-18.),&text,c);
    }
}
pub(super) fn overlay(p:&Painter,v:&View,b:&Book,focus:Focus,code:Option<u16>,values:&[Color]){
    if (b.show.ruler||code==Some(244))&&let Some(l)=b.line{line(p,v,l,&b.scale);}
    if b.show.counts&&b.groups.iter().any(|g|g.visible&&!g.points.is_empty()){counts(p,v,b,focus);}
    if b.show.notes{notes(p,v,b,focus);}
    if b.show.samples{samples(p,v,b,focus,values);}
}
impl Desk{
    pub fn measure_overlay(&self,ui:&Ui){
        if !self.view.rect.is_positive()||!self.measures.key.as_ref().is_some_and(|key|key.matches(self)){return;}
        let (book,focus)=self.measures.display();
        let p=ui.painter_at(self.view.rect);
        let values=self.measures.sampling.as_ref().map_or(&[][..],|s|s.result.as_slice());
        overlay(&p,&self.view,book,focus,self.current_measure(),values);
        if let Some(d)=&self.measures.drag&&d.discard{
            badge(&p,self.view.screen(pos(d.current))+vec2(0.,-32.),"松开移除",GOLD);
        }
    }
}
