//! The rectangle is a transient proposal until pen-up. No moving or aborted
//! box can dirty an MDS, invalidate an image, or delay a concurrent stroke.
use super::*;
use crate::gesture::Gesture;

#[derive(Default)]
pub(super) struct Tools {
    pub edit:bool,
    pub create:bool,
    pub hidden:bool,
    pub seams:bool,
    drag:Option<Drag>,
    fingers:Gesture,
    pub error:String,
}
struct Drag{
    owner:(Source,u64),
    key:u64,
    serial:u64,
    full:bool,
    kind:Kind,
    start:Pos2,
    last:Pos2,
    area:Area,
}
#[derive(Clone,Copy)]
enum Kind{
    Pan,Compare,New,Move(usize,Area),Corner(usize,Area,usize,bool),
}
fn shape([x,y,w,h]:Area)->Rect{
    Rect::from_min_size(pos2(x as f32,y as f32),vec2(w as f32,h as f32))
}
fn clipped(p:Pos2,[w,h]:[u32;2])->Pos2{
    pos2(p.x.round().clamp(0.,w as f32),p.y.round().clamp(0.,h as f32))
}
fn resized(a:Pos2,b:Pos2,size:[u32;2],ratio:Option<f32>)->Area{
    let a=clipped(a,size);
    let mut b=clipped(b,size);
    if let Some(k)=ratio.filter(|v|*v>0.&&v.is_finite()){
        let delta=b-a;
        let dx=delta.x.abs().min(delta.y.abs()*k);
        b=a+vec2(dx*delta.x.signum(),dx/k*delta.y.signum());
    }
    let r=Rect::from_two_pos(a,clipped(b,size));
    [r.left()as i32,r.top()as i32,r.width()as i32,r.height()as i32]
}
fn moved([x,y,w,h]:Area,delta:Vec2,[width,height]:[u32;2])->Area{
    [(x+delta.x.round().clamp(-1e6,1e6)as i32).clamp(0,(width as i32-w).max(0)),
     (y+delta.y.round().clamp(-1e6,1e6)as i32).clamp(0,(height as i32-h).max(0)),w,h]
}
fn color(raw:&str)->Color32{
    let n=u32::from_str_radix(raw.trim_start_matches('#'),16).unwrap_or(0xb7172d);
    Color32::from_rgb((n>>16)as u8,(n>>8)as u8,n as u8)
}
pub(super) fn grid([w,h]:[u32;2],cols:u32,rows:u32)->Vec<Frame>{
    let (cols,rows)=(cols.min(w).clamp(1,10),rows.min(h).clamp(1,10));
    let mut out=Vec::with_capacity((cols*rows)as usize);
    for y in 0..rows{for x in 0..cols{
        let (a,b)=(x*w/cols,y*h/rows);
        let mut f=Frame::new([a as i32,b as i32,((x+1)*w/cols-a)as i32,((y+1)*h/rows-b)as i32]);
        f.name=format!("区域 {}",out.len()+1);
        out.push(f);
    }}
    out
}
impl Tools{
    pub fn captured(&self)->bool{self.drag.is_some()||self.fingers.active()}
    pub fn cancel(&mut self,b:Option<&mut Book>)->bool{
        let had=self.captured()||self.create;
        if let Some(b)=b{b.moving=false;}
        self.drag=None;self.create=false;self.fingers=Gesture::default();had
    }
    fn grab(&self,b:&mut Book,full:bool,v:View,pos:Pos2)->Option<Kind>{
        if self.hidden||self.create{return None;}
        let here=v.document(pos);
        let at=b.selected[full as usize];
        if let Some(frame)=b.frame(full)&&!frame.locked{
            let r=shape(frame.area);
            if let Some((i,_))=v.corners(r.min,r.max).iter().enumerate()
                .map(|(i,c)|(i,c.distance(pos))).filter(|(_,d)|*d<14.)
                .min_by(|a,b|a.1.total_cmp(&b.1)){
                return Some(Kind::Corner(at,frame.area,i,frame.ratio_lock));
            }
        }
        if let Some(i)=b.frames(full).iter().rposition(|f|shape(f.area).contains(here)){
            b.select(full,i);
            let f=b.frame(full)?;
            return Some(if f.locked{Kind::Pan}else{Kind::Move(i,f.area)});
        }
        None
    }
    pub fn pointer(&mut self,d:&Desk,b:&mut Book,full:bool,scene:&mut stage::SceneView,p:Pointer,pos:Pos2)->bool{
        let Some(v)=(if full{b.view}else{Some(d.view)})else{return false;};
        if !pos.is_finite()||!v.rect.is_positive(){return self.cancel(Some(b));}
        if !self.captured()&&(!v.rect.contains(pos)||d.context.layer_id_at(pos).is_some_and(|l|l.order>egui::Order::Background)){return false;}
        if p.source==Source::Finger&&self.drag.is_none(){
            if !full{return false;}
            if p.phase!=Phase::Down&&!self.fingers.contains(p.id){return false;}
            if let Some(v)=b.view.as_mut(){let _=self.fingers.process(p,pos,v,false);}
            return true;
        }
        if self.fingers.active(){return true;}
        let owner=(p.source,p.id);
        let now=v.document(pos);
        if p.phase==Phase::Down&&self.drag.is_none(){
            let split=(now.x/v.size.x-scene.split).abs()*v.size.x*v.zoom;
            let kind=if p.buttons&6!=0{Kind::Pan}
                else if full&&scene.compare&&split<15.{Kind::Compare}
                else if let Some(k)=self.grab(b,full,v,pos){k}
                else if self.edit&&v.hit(pos){Kind::New}
                else{Kind::Pan};
            if !full&&matches!(kind,Kind::Pan)&&p.buttons&6!=0{return false;}
            self.drag=Some(Drag{owner,key:b.key,serial:b.serial,full,kind,start:now,last:pos,area:[0;4]});
            b.moving=!matches!(kind,Kind::Compare|Kind::Pan);
            return true;
        }
        let Some(drag)=&mut self.drag else{return false;};
        if drag.owner!=owner{return true;}
        if p.phase==Phase::Cancel||b.key!=drag.key||b.serial!=drag.serial||full!=drag.full{
            return self.cancel(Some(b));
        }
        let size=b.size(d,full);
        match drag.kind{
            Kind::Pan=>if full&&let Some(v)=b.view.as_mut(){v.gesture(drag.last,pos,1.,0.);},
            Kind::Compare=>{scene.split=(now.x/v.size.x).clamp(0.,1.);},
            Kind::New=>drag.area=resized(drag.start,now,size,None),
            Kind::Move(_,a)=>drag.area=moved(a,now-drag.start,size),
            Kind::Corner(_,a,c,lock)=>{
                let r=shape(a);
                let axis=[r.left_top(),r.right_top(),r.right_bottom(),r.left_bottom()];
                drag.area=resized(axis[(c+2)%4],axis[c]+(now-drag.start),size,lock.then_some(r.width()/r.height()));
            }
        }
        drag.last=pos;
        if p.phase==Phase::Up{
            let Drag{kind,area,..}=self.drag.take().unwrap();b.moving=false;
            if area[2]>0&&area[3]>0{
                match kind{
                    Kind::New=>{
                        let mut item=Frame::new(area);
                        item.name=format!("区域 {}",b.frames(full).len()+1);
                        match b.add(full,vec![item],d.now){
                            Ok(())=>{self.create=false;self.error.clear();},
                            Err(e)=>self.error=e,
                        }
                    }
                    Kind::Move(at,old)|Kind::Corner(at,old,_,_) if area!=old=>{
                        b.remember();
                        if let Some(f)=b.frame_list(full).and_then(|v|v.get_mut(at)){
                            f.area=area;
                            b.touch(d.now);b.invalidate();
                        }
                    }
                    _=>{}
                }
            }
        }
        true
    }
    pub fn paint(&self,ui:&Ui,b:&Book,full:bool,v:&View){
        if !v.rect.is_positive()||self.hidden{return;}
        let p=ui.painter().with_clip_rect(v.rect.intersect(ui.clip_rect()));
        let active=b.selected[full as usize];
        let draw=|a:Area,c:Color32,fill:f32,width:f32,label:&str,selected:bool|{
            if a[2]<=0||a[3]<=0{return;}
            let r=shape(a);
            let q=v.corners(r.min,r.max);
            let bounds=Rect::from_points(&q);
            if !bounds.intersects(p.clip_rect()){return;}
            p.add(egui::Shape::convex_polygon(q.to_vec(),c.gamma_multiply(fill),Stroke::new(width,c)));
            if selected{
                for i in 0..4{
                    let point=q[i];
                    let len=14f32.min(point.distance(q[(i+1)%4])*0.28);
                    for j in [(i+1)%4,(i+3)%4]{
                        let dir=(q[j]-point).normalized();
                        p.line_segment([point,point+dir*len],Stroke::new(3.0,c));
                    }
                    p.circle_filled(point,4.,Color32::WHITE);
                    p.circle_stroke(point,4.,Stroke::new(1.5,c));
                }
            }
            if bounds.width()>58.&&bounds.height()>19.{
                let text=label.chars().take((bounds.width()/13.).min(36.)as usize).collect::<String>();
                let galley=p.layout_no_wrap(text,egui::FontId::proportional(12.),Color32::WHITE);
                let body=Rect::from_min_size(q[0]+vec2(4.,4.),galley.size()+vec2(10.,4.));
                p.rect_filled(body,3,c);
                p.galley(body.min+vec2(5.,2.),galley,Color32::WHITE);
            }
        };
        for (i,f) in b.frames(full).iter().enumerate(){
            let selected=i==active;
            let area=self.drag.as_ref().filter(|d|matches!(d.kind,Kind::Move(n,_)|Kind::Corner(n,_,_,_) if n==i)&&d.area[2]>0&&d.area[3]>0).map_or(f.area,|d|d.area);
            let c=if f.enabled{color(&f.color)}else{Color32::GRAY};
            let edge=c.gamma_multiply(if selected{1.}else{(f.border as f32).clamp(0.08,1.)});
            let name=format!("{} · {}% {}",f.name,(f.strength*100.).round(),if f.locked{"锁定"}else{""});
            draw(area,edge,(f.fill as f32).clamp(0.,1.),(f.stroke as f32).clamp(0.5,6.),&name,selected&&!f.locked);
            if self.seams&&f.overlap>0{
                let r=shape(area).expand(f.overlap as f32).intersect(Rect::from_min_size(Pos2::ZERO,v.size));
                p.add(egui::Shape::closed_line(v.corners(r.min,r.max).to_vec(),Stroke::new(1.,c.gamma_multiply(0.6))));
            }
        }
        if let Some(d)=&self.drag&&matches!(d.kind,Kind::New){
            draw(d.area,ACCENT,0.08,1.5,&format!("{} × {}",d.area[2],d.area[3]),true);
        }
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn reversed_corners_clipping_and_ratio_do_not_escape(){
        assert_eq!(resized(pos2(50.,40.),pos2(-1.,9.),[63,64],None),[0,9,50,31]);
        assert_eq!(resized(pos2(50.,40.),pos2(-1.,30.),[63,64],Some(2.)),[30,30,20,10]);
        assert_eq!(moved([23,31,20,9],vec2(123.,-66.),[60,45]),[40,0,20,9]);
    }
    #[test]
    fn uneven_grid_covers_entire_document_once(){
        let v=grid([53,19],4,3);
        for y in 0..19{for x in 0..53{
            let pt=pos2(x as f32+0.5,y as f32+0.5);
            assert_eq!(v.iter().filter(|f|shape(f.area).contains(pt)).count(),1);
        }}
    }
}
