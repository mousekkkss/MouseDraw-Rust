use super::*;
#[derive(Default)]
pub(super) struct Cache{
    lines:Vec<Vec<Point>>,count:usize,zoom:f32,
}
impl Cache{
    fn advance(&mut self,v:&Vector,zoom:f32,ctx:&Context){
        let factor=zoom/self.zoom.max(0.00001);
        if !(0.5..=2.).contains(&factor){*self=Self{zoom,..Default::default()};}
        let tolerance=(0.55/zoom as f64).clamp(0.015,2.);
        let initial=self.count;
        for curve in v.items.iter().skip(self.lines.len()).take(150){
            let mut line=curve.flatten(tolerance,65536)
                .unwrap_or_else(|_|curve.nodes.iter().map(|n|n.at).collect());
            if curve.closed&&!line.is_empty(){line.push(line[0]);}
            self.count+=line.len();self.lines.push(line);
            if self.count-initial>3072{break;}
        }
        if self.lines.len()<v.items.len(){ctx.request_repaint();}
    }
}
fn screen(view:&View,p:Point)->Pos2{view.screen(pos2(p.x as f32,p.y as f32))}
fn line(painter:&egui::Painter,v:&[Point],view:&View,d:Point,s:Stroke){
    if v.len()<2{return;}
    let step=v.len().div_ceil(4096);
    let mut screen_points:Vec<_>=v.iter().step_by(step).map(|&q|screen(view,q+d)).collect();
    if (v.len()-1)%step!=0{screen_points.push(screen(view,*v.last().unwrap()+d));}
    painter.add(egui::Shape::line(screen_points,s));
}
fn border(painter:&egui::Painter,b:Bounds,view:&View,stroke:Stroke,handles:bool){
    let corners=[b.min,Point::new(b.max.x,b.min.y),b.max,Point::new(b.min.x,b.max.y)];
    let points=corners.map(|p|screen(view,p));
    painter.add(egui::Shape::closed_line(points.to_vec(),stroke));
    if handles{for p in points{marker(painter,p,stroke.color,false);}}
}
fn marker(painter:&egui::Painter,at:Pos2,c:C,active:bool){
    let size=if active{8.}else{6.};
    let rect=Rect::from_center_size(at,vec2(size,size));
    painter.rect_filled(rect,1.,if active{c}else{C::WHITE});
    painter.rect_stroke(rect,1.,Stroke::new(1.3,c),egui::StrokeKind::Middle);
}
fn handles(painter:&egui::Painter,n:Node,view:&View,color:C){
    let p=screen(view,n.at);
    for q in [n.enter,n.exit]{
        let arm=screen(view,q);
        if (p-arm).length_sq()<4.{continue;}
        painter.line_segment([p,arm],Stroke::new(1.,color));
        painter.circle_filled(arm,3.5,C::WHITE);
        painter.circle_stroke(arm,3.,Stroke::new(1.5,color));
    }
}
fn draw_curve(painter:&egui::Painter,c:&Curve,view:&View,s:Stroke,draw_nodes:bool,arms:bool){
    let Ok(mut pts)=c.flatten((0.45/view.zoom as f64).max(0.01),32768)else{return;};
    if c.closed&&!pts.is_empty(){pts.push(pts[0]);}
    line(painter,&pts,view,Point::ZERO,s);
    if draw_nodes&&c.nodes.len()<1800{
        for &n in &c.nodes{
            if arms{handles(painter,n,view,s.color);}
            marker(painter,screen(view,n.at),s.color,false);
        }
    }
}
impl Desk{
    pub fn paths_overlay(&mut self,ui:&mut Ui){
        if !self.paths.visible&&!self.paths.editing(){return;}
        let view=&self.view;
        let clip=view.rect.intersect(ui.clip_rect());
        if !clip.is_positive(){return;}
        let painter=ui.painter_at(clip);
        let p=&self.paths.prefs;
        let [r,g,b]=p.tint;
        let color=C::from_rgb(r,g,b);
        let stroke=Stroke::new(p.weight,color);
        let drag=self.paths.drag.as_ref();
        let tool=self.input.extra.filter(|v|Self::paths_tool(*v));
        let anchors=matches!(tool,Some(288|290|294))||self.paths.panel&&p.handles;
        if let Some(index)=self.paths.index.as_ref().filter(|idx|idx.key.current(self))
            &&let Some(src)=index.find(&self.paths.current){
            let cache=&mut self.paths.rendering;
            cache.advance(src,view.zoom,ui.ctx());
            let mut count=0;
            for (i,(c,points)) in src.items.iter().zip(&cache.lines).enumerate(){
                let selected=self.paths.chosen.contains(&i);
                let movement=drag.filter(|v|matches!(v.code,289|293)&&v.hit.is_some_and(|h|h.curve==i||selected));
                let offset=movement.map_or(Point::ZERO,|d|if d.shift{tools::snap(d.start(),d.end())-d.start()}else{d.end()-d.start()});
                let s=if selected{Stroke::new(p.weight+0.6,color)}else{stroke};
                if let Some(d)=drag.filter(|d|d.hit.is_some_and(|h|h.curve==i)&&d.action==Some(Action::Move))
                    &&let Some(hit)=d.hit.filter(|h|matches!(h.part,Handle::Anchor|Handle::In|Handle::Out))
                    &&c.nodes.len()<1800{
                    let mut preview=c.clone();
                    let n=&mut preview.nodes[hit.node];
                    let a=match hit.part{Handle::In=>n.enter,Handle::Out=>n.exit,_=>n.at};
                    n.bend(hit.part,a+d.end()-d.start(),d.alt);
                    draw_curve(&painter,&preview,view,s,true,p.handles);continue;
                }
                line(&painter,points,view,offset,s);
                if selected&&p.show_bounds&&let Some(mut bb)=c.bounds(){
                    bb.min=bb.min+offset;bb.max=bb.max+offset;
                    border(&painter,bb,view,Stroke::new(1.,color.linear_multiply(0.68)),false);
                }
                if anchors&&count+c.nodes.len()<=1800{
                    for (j,&n) in c.nodes.iter().enumerate(){
                        let focus=selected&&self.paths.node==Some(j);
                        if p.handles&&focus{handles(&painter,n,view,color);}
                        marker(&painter,screen(view,n.at+offset),color,focus);
                    }
                    count+=c.nodes.len();
                }
            }
        }
        if let Some(pen)=&self.paths.draft{
            draw_curve(&painter,&pen.curve,view,stroke,true,p.handles);
            if p.rubber&&let Some(last)=pen.curve.nodes.last()&&let Some(hover)=self.input.hover{
                let mut c=Curve::new("preview");c.nodes.push(*last);
                let mut next=if let Some(d)=drag{Node::at(d.start())}else{
                    let v=view.document(hover);Node::at(Point::new(v.x as f64,v.y as f64))
                };
                if let Some(d)=drag&&!d.alt{next.enter=next.at-(d.end()-d.start());}
                c.nodes.push(next);
                draw_curve(&painter,&c,view,Stroke::new(1.,color),false,false);
            }
        }
        if let Some(d)=drag{
            if let Some(g)=d.primitive(p){
                if let Ok(v)=self.build_shape(&g){
                    for c in &v.items{draw_curve(&painter,c,view,stroke,false,false);}
                    let caption=if matches!(g.kind,Kind::Line|Kind::Arrow){format!("{:.1} px",g.w)}
                        else{format!("{:.0} × {:.0} px",g.w,g.h)};
                    let at=screen(view,d.end())+vec2(14.,14.);
                    let bb=Rect::from_min_size(at,vec2(124.,24.));
                    painter.rect_filled(bb,4.,C::from_black_alpha(186));
                    painter.text(bb.center(),Align2::CENTER_CENTER,caption,FontId::proportional(12.),C::WHITE);
                }
            }else if d.code==285||d.code==288&&p.pen==Pen::Free||d.action==Some(Action::Redraw){
                let pts:Vec<_>=d.points.iter().step_by(d.points.len().div_ceil(4096)).map(tools::point).collect();
                let live=if d.code==285{
                    let [r,g,b]=self.color;
                    Stroke::new((self.brushes[0].size*view.zoom).clamp(1.,128.),C::from_rgb(r,g,b))
                }else{stroke};
                line(&painter,&pts,view,Point::ZERO,live);
            }else if d.code==288&&d.action.is_none(){
                let n=Node{at:d.start(),exit:d.end(),enter:if d.alt{d.start()}else{d.start()-(d.end()-d.start())},smooth:!d.alt};
                handles(&painter,n,view,color);marker(&painter,screen(view,n.at),color,true);
            }else if d.hit.is_none(){
                border(&painter,Bounds::new(d.start(),d.end()),view,stroke,false);
            }
        }
    }
}
