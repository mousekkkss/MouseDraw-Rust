//! Handle layout is shared by hit testing and painting. Control sizes and
//! offsets stay in logical display points at every zoom, rotation and DPI.
use super::{Align2,C,Control,Drafting,FontId,Grip,Pos2,Rect,Shape,Stroke,Vec2,View,vec2};
use Control::*;

const BUTTON:Vec2=Vec2{x:44.,y:29.};
const BLUE:C=C::from_rgb(68,147,228);
const DARK:C=C::from_rgb(31,42,57);

impl Control{
    pub(super) fn button(self)->bool{matches!(self,Close|Lock|Stamp|Done|Undo|Redo)}
}
impl Drafting{
    pub(super) fn grips(&self,v:&View,mode:Shape)->Vec<Grip>{
        if v.rect.width()<54.||v.rect.height()<47.{return Vec::new();}
        let d=&self.sheet.draft;
        let pixel=1./v.zoom;
        let mut list=Vec::new();
        let mut point=|kind,at|{
            let at=v.screen(at);
            if !v.rect.expand(10.).contains(at){return;}
            list.push(Grip{kind,anchor:at,at});
        };
        if let Some(b)=d.block{
            for i in 0..10{point(Block(i),b.handle(i,pixel));}
        }
        if let Some(b)=d.bow{
            point(Bow(0),b.a);
            point(Bow(1),b.b);
            point(if mode==Shape::Line{Move}else{Bow(2)},b.mid());
        }
        if let Some(r)=d.ring{
            point(Ring(0),r.center);
            point(Ring(1),r.rim);
        }
        if !d.locked{
            for (i,node) in d.nodes.iter().enumerate(){
                point(Node(i),node.at);
                let tangent=d.tangent(i);
                if tangent.length()>pixel*13.{
                    if i>0||d.closed{point(Handle(i,false),node.at-tangent);}
                    if i+1<d.nodes.len()||d.closed{point(Handle(i,true),node.at+tangent);}
                }
                if mode==Shape::Path&&(i+1<d.nodes.len()||d.closed){
                    let b=d.span(i);
                    if b.a.distance(b.b)>pixel*31.{
                        let at=if b.rise.abs()<0.0001{
                            b.mid()+(d.tangent(i)-d.tangent((i+1)%d.nodes.len()))*0.375
                        }else{b.mid()};
                        point(Curve(i),at);
                    }
                }
            }
            if mode==Shape::Path&&d.nodes.len()>1{
                let mut r=Rect::NOTHING;
                for node in &d.nodes{r.extend_with(node.at);}
                point(Move,r.center()+vec2(0.,0.5*r.height()+33.*pixel));
            }
        }
        // Only a fixed number of handles are displaced. Large spline paths
        // must stay linear in the number of nodes, including while dragging.
        if !matches!(mode,Shape::Path|Shape::Pen){
            let bounds=v.rect.shrink(11.);
            for i in 0..list.len(){
                let p=list[i].at;
                let conflict=|q:Pos2|list[..i].iter().any(|g|g.at.distance_sq(q)<17.*17.);
                let mut q=bounds.clamp(p);
                if conflict(q){
                    for n in 0..24{
                        let shift=Vec2::angled(n as f32*std::f32::consts::FRAC_PI_4)*(23.*(n/8+1)as f32);
                        let alt=bounds.clamp(p+shift);
                        if !conflict(alt){q=alt;break;}
                    }
                }
                list[i].at=q;
            }
        }
        let mut controls=Vec::with_capacity(6);
        let ready=d.nodes.len()>=2||d.bow.is_some()||d.block.is_some()||d.ring.is_some();
        if !d.locked&&d.nodes.len()>=3{controls.push(Close);}
        if ready{controls.push(if mode==Shape::Pen{Lock}else{Stamp});}
        if d.anchor().is_some(){controls.push(Done);}
        if !d.locked&&!self.sheet.past.is_empty(){controls.push(Undo);}
        if !d.locked&&!self.sheet.future.is_empty(){controls.push(Redo);}
        let bounds=v.rect.shrink2(BUTTON*0.5+vec2(4.,4.));
        let base=d.anchor().map(|p|v.screen(p)).unwrap_or_else(||v.rect.center_top()+vec2(0.,135.));
        let anchor=bounds.clamp(base);
        let dx=if anchor.x<v.rect.center().x{49.}else{-49.};
        for (j,kind) in controls.into_iter().enumerate(){
            let mut at=bounds.clamp(anchor+vec2(j as f32*dx,-39.));
            'place: for row in [-1.,1.,-2.,2.,-3.,3.]{
                for col in 0..13{
                    let x=if col%2==0{col/2}else{-(col+1)/2};
                    let p=bounds.clamp(anchor+vec2((j as f32+x as f32)*dx,row*40.));
                    if p.distance(anchor)<26.{continue;}
                    if list.iter().all(|g|{
                        let gap=if g.kind.button(){BUTTON+vec2(3.,3.)}else{BUTTON*0.5+vec2(12.,12.)};
                        let offset=(g.at-p).abs();
                        offset.x>gap.x||offset.y>gap.y
                    }){at=p;break 'place;}
                }
            }
            list.push(Grip{kind,anchor,at});
        }
        list
    }
    pub(super) fn hit(&self,v:&View,mode:Shape,p:Pos2)->Option<Control>{
        self.grips(v,mode).into_iter().filter(|g|{
            if g.kind.button(){
                Rect::from_center_size(g.at,BUTTON+vec2(2.,3.)).contains(p)
            }else{g.at.distance_sq(p)<12.5*12.5}
        }).min_by(|a,b|a.at.distance_sq(p).total_cmp(&b.at.distance_sq(p))).map(|g|g.kind)
    }
    pub(super) fn draw(&self,p:&egui::Painter,v:&View,mode:Shape){
        let d=&self.sheet.draft;
        let grips=self.grips(v,mode);
        let line=Stroke::new(1.,C::from_rgba_unmultiplied(131,197,250,190));
        if let Some(b)=d.block{
            p.line_segment([v.screen(b.handle(1,1./v.zoom)),v.screen(b.handle(9,1./v.zoom))],line);
        }
        if let Some(r)=d.ring{p.line_segment([v.screen(r.center),v.screen(r.rim)],line);}
        for g in &grips{
            if let Handle(i,_)=g.kind{p.line_segment([v.screen(d.nodes[i].at),g.at],line);}
            if !g.kind.button()&&g.at!=g.anchor{p.line_segment([g.at,g.anchor],line);}
        }
        for g in grips{
            let held=self.grab.as_ref().is_some_and(|grab|grab.kind==g.kind);
            let accent=if held{C::from_rgb(248,181,72)}else{BLUE};
            if g.kind.button(){
                let label=match g.kind{
                    Close=>if d.closed{"打开"}else{"闭合"},
                    Lock=>if d.locked{"解锁"}else{"锁定"},
                    Stamp=>"盖印",Done=>if mode==Shape::Pen{"清除"}else{"确定"},
                    Undo=>"撤销",Redo=>"重做",_=>continue,
                };
                let rect=Rect::from_center_size(g.at,BUTTON);
                p.rect_filled(rect,9.,if held||matches!(g.kind,Stamp|Lock){accent}else{DARK});
                p.rect_stroke(rect,9.,Stroke::new(1.,C::from_white_alpha(55)),egui::StrokeKind::Inside);
                p.text(g.at,Align2::CENTER_CENTER,label,FontId::proportional(12.5),C::WHITE);
                continue;
            }
            let square=matches!(g.kind,Node(i) if !d.nodes[i].smooth)||matches!(g.kind,Block(0..=7));
            let center=matches!(g.kind,Move|Block(8)|Ring(0));
            let small=matches!(g.kind,Handle(..)|Curve(_));
            let radius=if held{8.}else if small{4.}else if center{8.}else{6.};
            let fill=if center||held||small{accent}else{C::WHITE};
            let edge=Stroke::new(1.6,if fill==C::WHITE{DARK}else{C::WHITE});
            if square{
                let r=Rect::from_center_size(g.at,Vec2::splat(radius*2.));
                p.rect_filled(r,1.,fill);
                p.rect_stroke(r,1.,edge,egui::StrokeKind::Middle);
            }else{
                p.circle(g.at,radius,fill,edge);
            }
            if center{
                for delta in [vec2(4.5,0.),vec2(0.,4.5)]{p.line_segment([g.at-delta,g.at+delta],Stroke::new(1.,C::WHITE));}
            }
        }
    }
}
