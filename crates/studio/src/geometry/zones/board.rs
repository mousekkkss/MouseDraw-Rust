use super::*;
use egui::CursorIcon;
mod draw;
pub(super) use draw::overlay;

#[derive(Clone,Copy,PartialEq,Eq)]
enum Hit{Pan,Content,Body(usize),Resize(usize),Create,Auto(usize),Clear}
pub(super) struct Drag{
    pub before:Draft,
    owner:(Source,u64),start:Pos2,last:Pos2,view:View,hit:Hit,changed:bool,
    origin:Vec<(usize,BoxPx)>,bounds:Option<BoxPx>,
}
pub(super) struct Pinch{a:(u64,Pos2),b:(u64,Pos2)}
impl Pinch{
    fn zoom(&mut self,v:&mut View,id:u64,p:Pos2){
        let (a,b)=(self.a.1,self.b.1);
        if id==self.a.0{self.a.1=p;}else{self.b.1=p;}
        let (u,w)=(b-a,self.b.1-self.a.1);
        if u.length()<2.||w.length()<2.{return;}
        v.gesture(a.lerp(b,0.5),self.a.1.lerp(self.b.1,0.5),w.length()/u.length(),w.angle()-u.angle());
    }
}
fn handles([x,y,w,h]:BoxPx)->[Point;8]{
    frame::HANDLES.map(|[u,v]|[x as f64+w as f64*u,y as f64+h as f64*v])
}
fn inside([x,y,w,h]:BoxPx,p:Point)->bool{
    p[0]>=x as f64&&p[0]<(x+w)as f64&&p[1]>=y as f64&&p[1]<(y+h)as f64
}
fn magnetic(d:&Draft,mut p:Point,dim:[u32;2],radius:f64)->Point{
    for axis in 0..2{
        let x=p[axis];let mut range=radius;
        let mut consider=|a:f64|{
            let dist=(x-a).abs();
            if dist<range{range=dist;p[axis]=a;}
        };
        let edge=dim[axis] as f64;
        for z in [0.,edge*0.5,edge]{consider(z);}
        for (i,item) in d.book.items.iter().enumerate(){
            if d.selected.contains(&i)||item.hidden{continue;}
            let a=item.area[axis] as f64;
            consider(a);consider(a+item.area[axis+2] as f64);
        }
    }
    p
}
// Use the same correction for every selected item. This also keeps the
// spacing unchanged if just one item reaches the edge of the page.
fn translation(d:&Draft,b:BoxPx,delta:Point,dim:[u32;2],radius:f64)->[i32;2]{
    let [x,y,w,h]=b.map(f64::from);
    let mut snapped=delta;
    if radius>0.{
        let mut best=[radius;2];
        for k in [0.,1.,0.5]{
            let before=[x+k*w+delta[0],y+k*h+delta[1]];
            let next=magnetic(d,before,dim,radius);
            for i in 0..2{
                let r=next[i]-before[i];
                if r!=0.&&r.abs()<best[i]{best[i]=r.abs();snapped[i]=delta[i]+r;}
            }
        }
    }
    [0,1].map(|a|(snapped[a].round() as i32).clamp(-b[a],dim[a] as i32-b[a]-b[a+2]))
}
fn sizing(mut start:Point,mut end:Point,opposite:Option<(BoxPx,usize)>,m:Modifiers,dim:[u32;2])->BoxPx{
    let mut axis=[true;2];
    let mut ratio=1.;
    if let Some((b,i))=opposite{
        let corners=handles(b);
        let shift=tx::sub(end,start);
        start=corners[(i+4)%8];end=tx::add(corners[i],shift);
        ratio=b[2] as f64/b[3] as f64;
        for a in 0..2{
            if frame::HANDLES[i][a]==0.5{
                axis[a]=false;start[a]=b[a] as f64;end[a]=start[a]+b[a+2] as f64;
            }else if m.alt{start[a]=(start[a]+corners[i][a])*0.5;}
        }
    }
    if m.shift&&axis==[true;2]{
        let [u,v]=tx::sub(end,start);
        let length=u.abs().max(v.abs()*ratio);
        end=tx::add(start,[length.copysign(u),(length/ratio).copysign(v)]);
    }
    let mut out=[0;4];
    for a in 0..2{
        let n=dim[a]as f64;
        if m.alt&&axis[a]{start[a]=2.*start[a]-end[a];}
        let low=start[a].min(end[a]).round().clamp(0.,n-1.);
        let high=start[a].max(end[a]).round().clamp(low+1.,n);
        out[a]=low as i32;out[a+2]=(high-low) as i32;
    }
    out
}
impl Panel{
    fn hit(&self,p:Pos2,touch:bool,pan:bool)->Hit{
        if pan||self.tool==LayoutTool::Hand||self.draft.book.locked{return Hit::Pan;}
        if self.tool==LayoutTool::Content&&self.draft.spec.is_some(){return Hit::Content;}
        let q=pt(self.view.document(p));
        if self.tool==LayoutTool::Draw{return if inside(self.full(),q){Hit::Create}else{Hit::Pan};}
        let limit=if touch{18.}else{8.5}/self.view.zoom as f64;
        if self.draft.free()&&let Some(item)=self.draft.current()
            && let Some(i)=frame::nearest(handles(item.area),q,limit){return Hit::Resize(i);}
        let candidates=self.draft.book.items.iter().enumerate().rev();
        for (i,v) in candidates{
            if !v.hidden&&inside(v.area,q){return Hit::Body(i);}
        }
        if let Some(i)=self.auto.iter().position(|b|inside(*b,q)){return Hit::Auto(i);}
        if self.draft.spec.is_some(){return Hit::Pan;}
        Hit::Clear
    }
    fn begin(&mut self,owner:(Source,u64),p:Pos2,hit:Hit,m:Modifiers){
        self.finish_control();
        let before=self.draft.clone();
        self.message.clear();
        if let Hit::Body(i)=hit{
            if (m.shift||m.command)&&self.draft.spec.is_none(){self.draft.toggle(i);}
            else if self.draft.selected.contains(&i){self.draft.focus=Some(i);}
            else{self.draft.select(Some(i));}
        }
        self.drag=Some(Drag{owner,start:p,last:p,view:self.view,hit,before,changed:false,origin:vec![],bounds:None});
    }
    fn motion(&mut self,d:&mut Drag,p:Pos2,m:Modifiers)->Result<()>{
        let start=pt(d.view.document(d.start));
        let at=pt(d.view.document(p));
        let delta=tx::sub(at,start);
        let radius=if self.snap&&!m.ctrl{5./d.view.zoom as f64}else{0.};
        if !d.changed{
            if d.start.distance(p)<if d.owner.0==Source::Finger{5.}else{2.}{return Ok(());}
            match d.hit{
                Hit::Create=>{self.draft.add([0,0,1,1])?;}
                Hit::Body(i)=>{
                    if !self.draft.selected.contains(&i){return Ok(());}
                    if m.alt&&self.draft.spec.is_none(){
                        let old=self.draft.selected.clone();
                        self.draft.duplicate(self.size)?;
                        for (&a,&b) in old.iter().zip(&self.draft.selected){
                            self.draft.book.items[b].area=d.before.book.items[a].area;
                        }
                    }
                    if !self.draft.free(){return Err("先解除切片与图层的联动，再移动".into());}
                    d.origin=self.draft.selected.iter().map(|&i|(i,self.draft.book.items[i].area)).collect();
                    d.bounds=self.draft.selection_bounds();
                }
                _=>{}
            }
            d.changed=true;
        }
        match d.hit{
            Hit::Pan=>{self.view=d.view;self.view.gesture(d.start,p,1.,0.);}
            Hit::Body(_)=>{
                if let Some(b)=d.bounds{
                    let mut shift=translation(&self.draft,b,delta,self.size,radius);
                    if m.shift{shift[usize::from(shift[0].abs()>=shift[1].abs())]=0;}
                    for &(i,mut b) in &d.origin{
                        b[0]+=shift[0];b[1]+=shift[1];self.draft.book.items[i].area=b;
                    }
                }
            }
            Hit::Resize(_)|Hit::Create=>{
                let end=if radius>0.{magnetic(&self.draft,at,self.size,radius)}else{at};
                let edge=if let Hit::Resize(i)=d.hit{d.before.current().map(|b|(b.area,i))}else{None};
                if let Some(v)=self.draft.current_mut(){v.area=sizing(start,end,edge,m,self.size);}
            }
            Hit::Content=>{
                if let (Some(old),Some(s))=(&d.before.spec,&mut self.draft.spec){
                    s.offset=tx::add(old.offset,delta).map(|v|v.clamp(-131072.,131072.));
                }
            }
            Hit::Auto(_)|Hit::Clear=>{}
        }
        Ok(())
    }
    pub(super) fn pointer(&mut self,p:Pointer,at:Pos2,m:Modifiers,pan:bool)->bool{
        if self.delivery.is_some()||self.awaiting{return false;}
        let up=p.phase==Phase::Up;
        let cancel=matches!(p.phase,Phase::Cancel|Phase::Leave);
        let owner=(p.source,p.id);
        if let Some(pair)=&mut self.pinch{
            if p.source!=Source::Finger||p.id!=pair.a.0&&p.id!=pair.b.0{return true;}
            if !cancel{pair.zoom(&mut self.view,p.id,at);}
            if up||cancel{
                let (id,q)=if p.id==pair.a.0{pair.b}else{pair.a};
                self.pinch=None;
                if up{self.begin((Source::Finger,id),q,Hit::Pan,m);}
            }
            return true;
        }
        if let Some(d)=&self.drag&&d.owner!=owner{
            if owner.0==Source::Finger&&d.owner.0==owner.0&&p.phase==Phase::Down{
                let pair=Pinch{a:(d.owner.1,d.last),b:(p.id,at)};
                self.interrupt();self.pinch=Some(pair);
            }
            return true;
        }
        if cancel{
            let consumed=self.drag.is_some();
            if consumed{self.interrupt();}
            self.hover=None;return consumed;
        }
        self.hover=self.view.rect.contains(at).then_some(at);
        if p.phase==Phase::Down{
            if self.hover.is_none(){return false;}
            let hit=self.hit(at,p.source==Source::Finger,pan||p.buttons&6!=0);
            self.begin(owner,at,hit,m);
            return true;
        }
        let Some(mut drag)=self.drag.take()else{return false;};
        drag.last=at;
        if (up||p.phase==Phase::Move)&&let Err(e)=self.motion(&mut drag,at,m){
            self.draft=drag.before;self.message=e;return true;
        }
        if !up{self.drag=Some(drag);return true;}
        if !drag.changed{
            if let Hit::Auto(i)=drag.hit&&let Some(&b)=self.auto.get(i){
                match self.draft.add(b){
                    Ok(_)=>self.remember(drag.before),
                    Err(e)=>self.message=e,
                }
            }else if drag.hit==Hit::Clear{self.draft.select(None);}
        }else if matches!(drag.hit,Hit::Body(_)|Hit::Create|Hit::Resize(_)|Hit::Content){
            if drag.hit==Hit::Create{self.tool=LayoutTool::Select;}
            self.remember(drag.before);
        }
        true
    }
}
