use super::*;
use crate::View;

type Vertex=(Pos2,Pos2);

/// Clip a temporarily translated glyph sheet in document space. Screen-space
/// scissoring alone would leak ink past the edges of a rotated sheet.
fn clipped(size:Vec2,warp:impl Fn(Point)->Point)->Vec<Vertex>{
    let mut polygon=[pos2(0.,0.),pos2(1.,0.),pos2(1.,1.),pos2(0.,1.)].map(|uv|{
        let q=warp(Point::new(uv.x*size.x,uv.y*size.y));
        (pos2(q.x,q.y),uv)
    }).to_vec();
    if !polygon.iter().all(|(p,_)|p.is_finite()){return vec![]}
    for (k,bound,sign) in [(0,0.,1.),(1,0.,1.),(0,size.x,-1.),(1,size.y,-1.)]{
        let Some(&mut_end)=polygon.last()else{break};
        let mut a=mut_end;
        let mut next=Vec::with_capacity(8);
        for &b in &polygon{
            let m=(a.0[k]-bound)*sign;
            let n=(b.0[k]-bound)*sign;
            if (m>=0.)!=(n>=0.){
                let t=m/(m-n);
                next.push((a.0.lerp(b.0,t),a.1.lerp(b.1,t)));
            }
            if n>=0.{next.push(b);}
            a=b;
        }
        polygon=next;
    }
    polygon
}
pub(in crate::typography) fn sheet(p:&Painter,v:&View,id:egui::TextureId,warp:impl Fn(Point)->Point){
    let polygon=clipped(v.size,warp);
    if polygon.len()<3{return}
    let mut mesh=egui::Mesh::with_texture(id);
    for (at,uv) in polygon{
        mesh.vertices.push(egui::epaint::Vertex{pos:v.screen(at),uv,color:C::WHITE});
    }
    for i in 2..mesh.vertices.len()as u32{mesh.add_triangle(0,i-1,i);}
    p.add(egui::Shape::mesh(mesh));
}
#[derive(Clone,Copy,PartialEq,Eq)]
enum Grip{Left,Right,Body}
pub(super) struct Grab{
    grip:Grip,
    start:Point,
    origin:Point,
    width:f32,
    transform:[f32;4],
}
impl Grab{
    fn new(spec:&Spec,v:&View,at:Pos2,width:f32,grip:Grip)->Self{
        let start=v.document(at);
        Self{grip,start:Point::new(start.x,start.y),origin:Point::new(spec.x,spec.y),width,transform:spec.matrix}
    }
    fn update(&self,spec:&mut Spec,v:&View,pos:Pos2){
        let loc=v.document(pos);
        let dx=loc.x-self.start.x;
        let dy=loc.y-self.start.y;
        if self.grip==Grip::Body{
            spec.x=(self.origin.x+dx).clamp(-1e7,1e7);
            spec.y=(self.origin.y+dy).clamp(-1e7,1e7);
            return
        }
        let [a,b,c,d]=self.transform;
        let det=a*d-b*c;
        if det.abs()<1e-10{return}
        let distance=(d*dx-c*dy)/det;
        let left=self.grip==Grip::Left;
        let w=(self.width+if left{-distance}else{distance}).clamp(1.,65536.);
        if left{
            spec.x=(self.origin.x+a*(self.width-w)).clamp(-1e7,1e7);
            spec.y=(self.origin.y+b*(self.width-w)).clamp(-1e7,1e7);
        }
        spec.box_width=w;
    }
}
fn vertices(t:&Spec,v:&View,[x,y,width,height]:[f32;4])->[Pos2;4]{
    [(x,y),(x+width,y),(x+width,y+height),(x,y+height)].map(|(u,w)|{
        let q=t.world(Point::new(u,w));
        v.screen(pos2(q.x,q.y))
    })
}
fn hit(spec:&Spec,v:&View,frame:[f32;4],pos:Pos2)->Option<Grip>{
    let [a,b,c,d]=vertices(spec,v,frame);
    if spec.path.is_none(){
        let left=a.lerp(d,0.5).distance(pos);
        let right=b.lerp(c,0.5).distance(pos);
        if left.min(right)<(a.distance(b)*0.34).clamp(8.,22.){
            return Some(if left<right{Grip::Left}else{Grip::Right})
        }
    }
    let q=v.document(pos);
    let local=spec.local(Point::new(q.x,q.y));
    let [x,y,w,h]=frame;
    Rect::from_min_size(pos2(x,y),vec2(w,h)).expand(8./v.zoom).contains(pos2(local.x,local.y)).then_some(Grip::Body)
}
fn draw(p:&Painter,corners:[Pos2;4],adjustable:bool){
    let [a,b,c,d]=corners;
    p.add(egui::Shape::convex_polygon(corners.to_vec(),C::from_gray(143).gamma_multiply(0.08),Stroke::new(1.,C::from_gray(141))));
    if !adjustable{return}
    let along=(b-a).normalized();
    for (top,base,sign) in [(a,d,-1.),(b,c,1.)]{
        let shift=along*(sign*8.);
        let start=top+shift;
        let end=base+shift;
        let length=start.distance(end);
        if length<0.1{continue}
        let n=(length/8.).ceil().clamp(1.,224.)as usize;
        for (wide,tint) in [(3.3,C::from_white_alpha(190)),(1.45,C::from_gray(97))]{
            let line=Stroke::new(wide,tint);
            p.line_segment([top,start],line);
            p.line_segment([base,end],line);
            for i in 0..n{
                let t=i as f32/n as f32;
                p.line_segment([start.lerp(end,t),start.lerp(end,t+0.6/n as f32)],line);
            }
        }
        let mid=start.lerp(end,0.5);
        p.circle(mid,5.,C::WHITE,Stroke::new(1.5,C::from_gray(108)));
    }
}
impl Dialog{
    pub(super) fn creative_canvas(&mut self,d:&Desk,ui:&Ui,dock:Rect,pop:Option<Rect>){
        let v=&d.view;
        if !v.rect.is_positive(){return}
        let frame=self.preview.creative_frame(&self.spec);
        let region=ui.clip_rect().intersect(v.rect);
        let response=ui.interact(region,ui.id().with("creative-type-frame"),Sense::click_and_drag());
        let pos=response.interact_pointer_pos();
        let clear=|q:Pos2|!dock.contains(q)&&!pop.is_some_and(|r|r.contains(q));
        if crate::widgets::double(&response)&&let Some(q)=pos&&clear(q)&&hit(&self.spec,v,frame,q).is_some(){
            self.creative.popup=Some(Page::Input);
            self.focus=true;
            self.reselect=true;
        }
        if !self.creative.cancelled&&!self.fixed&&!self.locked&&response.drag_started()
            &&let Some(q)=ui.input(|i|i.pointer.press_origin())&&clear(q)
            &&let Some(part)=hit(&self.spec,v,frame,q){
            self.creative.grab=Some(Grab::new(&self.spec,v,q,frame[2],part));
        }
        if let (Some(drag),Some(q))=(&self.creative.grab,pos)
            &&(response.dragged()||response.drag_stopped()){
            let pose=|t:&Spec|[t.x,t.y,t.box_width];
            let before=pose(&self.spec);
            drag.update(&mut self.spec,v,q);
            if before!=pose(&self.spec){self.serial+=1;}
        }
        if response.drag_stopped()||!ui.input(|i|i.pointer.any_down()){self.creative.grab=None;}
        let p=ui.painter_at(region);
        self.preview.creative_paint(&p,v,&self.spec,self.layer.is_some(),self.serial);
        let box_=self.preview.creative_frame(&self.spec);
        draw(&p,vertices(&self.spec,v,box_),!self.locked&&!self.fixed&&self.spec.path.is_none());
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn transformed_ink_stays_within_the_paper_after_drag(){
        let size=vec2(240.,120.);
        let out=clipped(size,|p|Point::new(52.+p.x-0.2*p.y,-18.+p.y+0.1*p.x));
        assert!((3..=8).contains(&out.len()));
        for (p,uv) in out{
            assert!(Rect::from_min_size(Pos2::ZERO,size).expand(0.001).contains(p));
            assert!((0.0..=1.).contains(&uv.x)&&(0.0..=1.).contains(&uv.y));
            assert!((p.x-(52.+uv.x*size.x-0.2*uv.y*size.y)).abs()<0.001);
        }
    }
    #[test]
    fn left_bracket_keeps_the_opposite_edge_still_in_a_rotated_mirror_view(){
        let mut spec=Spec{x:240.,y:128.,matrix:[1.2,0.3,-0.25,1.1],box_width:290.,..Default::default()};
        let mut v=View::new([1200,950]);
        v.layout(Rect::from_min_size(Pos2::ZERO,vec2(950.,700.)));
        v.mirror=true;
        v.radians=0.46;
        let initial=vertices(&spec,&v,[0.,0.,290.,80.]);
        let edge=initial[0].lerp(initial[3],0.5);
        let shift=(initial[1]-initial[0])*0.2;
        let grab=Grab::new(&spec,&v,edge,290.,Grip::Left);
        grab.update(&mut spec,&v,edge+shift);
        let changed=vertices(&spec,&v,[0.,0.,spec.box_width,80.]);
        assert!((spec.box_width-232.).abs()<0.002);
        assert!(changed[1].distance(initial[1])<0.002);
    }
}
