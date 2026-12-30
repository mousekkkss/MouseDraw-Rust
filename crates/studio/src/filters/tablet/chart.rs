use super::*;
use egui::{Shape,StrokeKind};
use mousedraw_tone::curve;

const UNIT:f32=65535.;
const DEFAULT:[Knot;2]=[Knot{input:0,output:0},Knot{input:65535,output:65535}];
pub(super) const NAMES:[&str;5]=["Y","R","G","B","A"];
pub(super) const COLORS:[C;5]=[C::from_gray(78),C::from_rgb(221,47,53),C::from_rgb(26,152,75),C::from_rgb(38,117,237),C::from_rgb(145,86,205)];
#[derive(Default)]
pub(super) struct Graph{
    pub channel:usize,
    pub point:Option<usize>,
    pub offset:Vec2,
}
pub(super) fn line(s:&Step,k:usize)->&[Knot]{
    let Op::Tone(a)=&s.op else{return &DEFAULT};
    if k<4{&a.curves[k]}else if !a.alpha_curve.is_empty(){&a.alpha_curve}else{&DEFAULT}
}
fn mutable(s:&mut Step,k:usize)->Option<&mut Vec<Knot>>{
    let Op::Tone(a)=&mut s.op else{return None;};
    let a=Arc::make_mut(a);
    if a.command!=79{return None;}
    if k<4{return Some(&mut a.curves[k]);}
    if a.alpha_curve.is_empty(){a.alpha_curve.extend(DEFAULT);}
    Some(&mut a.alpha_curve)
}
fn location(r:Rect,n:Knot)->Pos2{pos2(r.left()+r.width()*n.input as f32/UNIT,r.bottom()-r.height()*n.output as f32/UNIT)}
fn delta(r:Rect,p:Pos2)->Knot{
    Knot{
        input:(((p.x-r.left())/r.width()).clamp(0.,1.)*UNIT).round()as u16,
        output:(((r.bottom()-p.y)/r.height()).clamp(0.,1.)*UNIT).round()as u16
    }
}
impl Graph{
    pub fn area(&self,r:Rect,scale:f32,bar:Rect,h:Rect)->Rect{
        let top=bar.bottom()+24.*scale;
        let bottom=if h.contains(r.center_bottom()-vec2(0.,20.*scale)){h.top()-15.*scale}else{r.bottom()-18.*scale};
        let edge=(r.width()-44.*scale).min(bottom-top).min(216.*scale).max(24.);
        let half=edge*0.5;
        let center=r.center()+self.offset;
        let low=pos2(r.left()+half+18.*scale,top+half);
        let high=pos2(r.right()-half-18.*scale,bottom-half).max(low);
        Rect::from_center_size(center.clamp(low,high),Vec2::splat(edge))
    }
    pub fn reset(&mut self,s:&mut Step){
        if let Some(points)=mutable(s,self.channel){*points=DEFAULT.to_vec();}
        self.point=None;
    }
    pub fn nearest(&self,s:&Step,layout:Layout,p:Pos2)->Option<usize>{
        line(s,self.channel).iter().enumerate().map(|(i,&v)|(i,location(layout.graph,v).distance(p)))
            .filter(|(_,d)|*d<=15.*layout.scale).min_by(|a,b|a.1.total_cmp(&b.1)).map(|v|v.0)
    }
    pub fn insert(&mut self,s:&mut Step,r:Rect,p:Pos2)->Option<usize>{
        let n=delta(r,p);
        let points=mutable(s,self.channel)?;
        let i=match points.binary_search_by_key(&n.input,|a|a.input){
            Ok(i)=>i,
            Err(i) if points.len()<256=>{points.insert(i,n);i}
            _=>return None,
        };
        self.point=Some(i);
        Some(i)
    }
    pub fn drag(&self,s:&mut Step,r:Rect,i:usize,p:Pos2){
        let Some(points)=mutable(s,self.channel)else{return;};
        if i>=points.len(){return;}
        let mut n=delta(r,p);
        let lo=if i==0{0}else{points[i-1].input.saturating_add(1)};
        let hi=if i+1==points.len(){65535}else{points[i+1].input.saturating_sub(1)};
        n.input=n.input.clamp(lo,hi);
        points[i]=n;
    }
    pub fn delete(&mut self,s:&mut Step){
        let Some(i)=self.point.take()else{return;};
        if let Some(line)=mutable(s,self.channel)&&i>0&&i+1<line.len(){line.remove(i);}
    }
    pub fn draw(&self,ui:&Ui,l:Layout,s:&Step){
        let r=l.graph;
        let painter=ui.painter();
        let ink=C::from_black_alpha(178);
        let faint=C::from_black_alpha(45);
        let white=C::from_white_alpha(202);
        let scale=l.scale;
        painter.rect(r,0.,C::from_white_alpha(30),Stroke::new(2.5*scale,white),StrokeKind::Middle);
        painter.rect_stroke(r,0.,Stroke::new(scale,ink),StrokeKind::Middle);
        for i in 1..3{
            let t=i as f32/3.;
            let at=r.min+r.size()*t;
            for (width,color)in [(1.6,C::from_white_alpha(88)),(0.8,faint)]{
                painter.hline(r.x_range(),at.y,Stroke::new(width*scale,color));
                painter.vline(at.x,r.y_range(),Stroke::new(width*scale,color));
            }
        }
        painter.line_segment([r.left_bottom(),r.right_top()],Stroke::new(0.9*scale,C::from_gray(165)));
        let color=COLORS[self.channel];
        let values=line(s,self.channel);
        let pts=(0..=192).map(|v|{
            let f=v as f32/192.;
            pos2(r.left()+f*r.width(),r.bottom()-r.height()*(curve(values,(f*UNIT)as f64)as f32/UNIT).clamp(0.,1.))
        }).collect::<Vec<_>>();
        painter.add(Shape::line(pts.clone(),Stroke::new(4.*scale,white)));
        painter.add(Shape::line(pts,Stroke::new(2.1*scale,color)));
        for (i,v)in values.iter().enumerate(){
            let at=location(r,*v);
            let sel=self.point==Some(i);
            let rad=if sel{7.}else if values.len()>40{2.}else{5.7};
            painter.circle(at,rad*scale,C::WHITE,Stroke::new(if sel{1.9}else{0.9}*scale,if sel{color}else{C::from_gray(157)}));
        }
        // The short grip above the plot moves the chart, never a knot.
        let grip=Rect::from_center_size(r.center_top()-vec2(0.,14.*scale),vec2(36.,5.)*scale);
        painter.rect(grip,4.,C::from_black_alpha(120),Stroke::new(0.9,white),StrokeKind::Middle);
        if let Some(i)=self.point&&let Some(point)=values.get(i){
            let title=format!("{}  {} → {}",NAMES[self.channel],point.input,point.output);
            let label=painter.layout_no_wrap(title,FontId::proportional(11.*scale),TEXT);
            let side=if point.output>32767{r.bottom()-18.*scale}else{r.top()+18.*scale};
            let center=pos2(r.center().x,side);
            let area=Rect::from_center_size(center,label.size()+vec2(15.,8.)*scale);
            painter.rect_filled(area,5.,C::from_black_alpha(174));
            painter.galley(center-label.size()*0.5,label,TEXT);
        }
    }
}
