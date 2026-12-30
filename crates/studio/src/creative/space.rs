//! One temporary ruler replaces another. It is independent of the document's
//! editable ruler collection and of the visibility of the projected grid.
use super::*;
use egui::{Mesh,Painter};
use std::sync::Arc;

#[derive(Clone,Copy,PartialEq)]
struct Pose{
    rect:Rect,pan:Vec2,angle:f32,mirror:bool,zoom:f32,
}
impl From<&View> for Pose{
    fn from(v:&View)->Self{Self{rect:v.rect,pan:v.pan,angle:v.radians,mirror:v.mirror,zoom:v.zoom}}
}
#[derive(Default)]
struct Cache{
    pose:Option<Pose>,
    lines:Arc<Mesh>,
}
pub(super) struct Space{
    pub rules:Rulers,
    pub grid:bool,
    pub align:bool,
    pub fine:bool,
    pub dense:bool,
    cache:Cache,
    pub restore:Option<View>,
}
impl Space{
    pub fn new(kind:Kind,size:[u32;2])->Self{
        let mut rule=Ruler::new(kind,size);
        rule.rays=if kind==Kind::Fisheye{8}else{18};
        rule.spacing=(f64::from(size[0].min(size[1]))/13.).clamp(2.,4096.);
        if matches!(kind,Kind::Isometric|Kind::Perspective3){rule.planes=[true,true,true]}
        // Visibility is always true in the constraint solver. Grid display
        // and projection of the stylus path are independently switchable.
        let rules=Rulers{active:rule.id.clone(),items:vec![rule],..Default::default()};
        Self{rules,grid:true,align:true,fine:false,dense:true,cache:Cache::default(),restore:None}
    }
    pub fn rule(&self)->&Ruler{&self.rules.items[0]}
    pub fn release(&mut self){self.cache=Cache::default();}
    pub fn rule_mut(&mut self)->&mut Ruler{
        self.cache.pose=None;
        &mut self.rules.items[0]
    }
    pub fn kind(&self)->Kind{self.rule().kind}
    pub fn set_spacing(&mut self,pixels:f64){
        if !pixels.is_finite(){return}
        let r=self.rule_mut();
        r.spacing=pixels.clamp(1.,8192.);
        if r.kind==Kind::Fisheye{
            let radius=(r.points[1]-r.points[0]).norm();
            r.rays=(radius/r.spacing).round().clamp(2.,12.)as usize;
        }
    }
    pub fn set_align(&mut self,align:bool){
        self.align=align;
        let r=self.rule_mut();
        r.horizon_lock=align;
        if r.kind.perspective()&&align{
            let level=(r.points[0].y+r.points[1].y)*0.5;
            r.points[0].y=level;
            r.points[1].y=level;
        }
    }
    pub fn camera(&mut self,cam:guides::Camera,size:[u32;2])->Result<(),String>{
        let r=self.rule_mut();
        cam.apply(r,size)?;
        if cam.roll!=0.{r.horizon_lock=false;self.align=false;}
        Ok(())
    }
    pub fn restore_camera(&mut self,v:&mut View)->bool{
        let Some(before)=self.restore.take()else{return false};
        // Camera lock may have changed while the control points were in
        // view. Preserve it, along with any subsequent layout resize.
        let area=v.rect;
        let lock=v.locked;
        *v=before;
        v.locked=lock;
        if v.rect!=area{v.layout(area);}
        true
    }
    pub fn locate(&mut self,v:&mut View){
        if self.restore_camera(v)||v.locked{return}
        self.restore=Some(*v);
        let r=self.rule();
        let mut area=Rect::from_min_size(Pos2::ZERO,v.size);
        for point in &r.points{area.extend_with(at(*point));}
        let room=(v.rect.size()-vec2(160.,196.)).max(vec2(70.,60.));
        let w=area.width().max(1.);
        let h=area.height().max(1.);
        let factor=(room.x/w).min(room.y/h)/v.zoom;
        v.gesture(v.screen(area.center()),v.rect.center()+vec2(-25.,40.),factor,-v.radians);
    }
    pub fn draw(&mut self,p:&Painter,v:&View){
        if !self.grid||v.zoom<=0.{return}
        let pose=Pose::from(v);
        if self.cache.pose!=Some(pose){
            let rect=Rect::from_points(&[v.rect.min,v.rect.right_top(),v.rect.max,v.rect.left_bottom()].map(|q|v.document(q)));
            let b=guides::Bounds::new(doc(rect.min),doc(rect.max));
            let r=self.rule();
            let lines=r.drawing(b,1./f64::from(v.zoom));
            let all=vanishing_count(r.kind);
            let centers:Vec<_>=r.points[..all].iter().map(|&q|v.screen(at(q))).collect();
            let mut mesh=Mesh::default();
            let project=|q|v.screen(at(q));
            for [a,z] in lines.grid{
                let a=project(a);
                let z=project(z);
                if !Rect::from_two_pos(a,z).expand(2.).intersects(v.rect){continue}
                if self.dense&&!centers.is_empty(){
                    faded_line(&mut mesh,a,z,&centers);
                }else{
                    let alpha=if self.dense{((r.spacing*v.zoom as f64/13.).clamp(0.2,1.)*94.)as u8}else{94};
                    ribbon(&mut mesh,a,z,alpha,alpha);
                }
            }
            for path in lines.strokes{
                for edge in path.windows(2){
                    ribbon(&mut mesh,project(edge[0]),project(edge[1]),158,158);
                }
            }
            self.cache=Cache{pose:Some(pose),lines:Arc::new(mesh)};
        }
        if !self.cache.lines.is_empty(){p.add(Shape::Mesh(self.cache.lines.clone()));}
    }
}
pub(super) fn vanishing_count(kind:Kind)->usize{
    match kind{Kind::Perspective1=>1,Kind::Perspective2=>2,Kind::Perspective3=>3,_=>0}
}
fn faded_line(mesh:&mut Mesh,a:Pos2,b:Pos2,centers:&[Pos2]){
    let delta=b-a;
    let length=delta.length();
    if length<0.01||!length.is_finite(){return}
    let u=delta/length;
    let mut t=[0.;17];
    t[1]=length;
    let mut n=2;
    for &center in centers.iter().take(3){
        let foot=(center-a).dot(u);
        if foot< -126.||foot>length+126.||center.distance(a+u*foot)>126.{continue}
        for step in [-126.,-55.,0.,55.,126.]{
            let dist=foot+step;
            if dist>0.&&dist<length{t[n]=dist;n+=1}
        }
    }
    t[..n].sort_unstable_by(f32::total_cmp);
    let opacity=|p:Pos2|{
        let d=centers.iter().map(|v|v.distance(p)).fold(126.,f32::min);
        let k=((d-5.)/121.).clamp(0.,1.);
        (4.+92.*k*k*(3.-2.*k))as u8
    };
    for pair in t[..n].windows(2){
        let (from,to)=(a+u*pair[0],a+u*pair[1]);
        ribbon(mesh,from,to,opacity(from),opacity(to));
    }
}
fn ribbon(mesh:&mut Mesh,a:Pos2,b:Pos2,left:u8,right:u8){
    let d=b-a;
    if !d.is_finite()||d.length_sq()<0.0001{return}
    let normal=vec2(-d.y,d.x).normalized();
    let index=mesh.vertices.len()as u32;
    for (q,alpha) in [(a,left),(b,right)]{
        let ink=C::from_rgba_unmultiplied(48,125,200,alpha);
        for (k,c) in [(-1.05,C::TRANSPARENT),(-0.26,ink),(0.26,ink),(1.05,C::TRANSPARENT)]{
            mesh.colored_vertex(q+normal*k,c);
        }
    }
    for n in index..index+3{
        mesh.add_triangle(n,n+1,n+4);
        mesh.add_triangle(n+1,n+5,n+4);
    }
}

impl Desk{
    pub(super) fn trajectory(&self,p:&Painter){
        let Some(space)=&self.creative.space else{return};
        let v=&self.view;
        let Some((a,track))=self.creative_trajectory()else{return};
        let color=Stroke::new(1.45,RED);
        if space.kind()==Kind::Fisheye{
            let mut last=v.screen(at(track.at(0.)));
            for i in 1..=192{
                let next=v.screen(at(track.at(i as f64/192.)));
                if last.is_finite()&&next.is_finite()&&next.distance(last)<v.rect.size().length()*0.25{
                    p.line_segment([last,next],color);
                }
                last=next;
            }
        }else{
            let center=v.screen(at(a));
            let dir=v.screen(at(track.at(1.)))-v.screen(at(track.at(0.)));
            if dir.length_sq()>1.0e-9{
                let extent=dir.normalized()*v.rect.size().length()*2.;
                p.line_segment([center-extent,center+extent],color);
            }
        }
    }
}
