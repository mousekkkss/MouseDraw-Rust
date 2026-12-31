//! Styled stacks keep an editable source independent of the colour below.
//! A pass-through group inherits its entry colour. Isolated groups and
//! clipping chains retain the amount removed by a deep knockout.
use super::*;
use super::source::{Local,Reader};

struct Node<'a>{
    layer:&'a Layer,program:Option<Arc<Program>>,adjust:Option<Arc<mousedraw_tone::Program>>,
    children:Vec<Node<'a>>,clips:Vec<Node<'a>>,
}
fn branches(doc:&Document,parent:Option<LayerId>,depth:usize)->Vec<Node<'_>>{
    if depth>64{return vec![]}
    let mut rows=Vec::<Node<'_>>::new();
    for layer in doc.layers.iter().filter(|l|l.parent==parent){
        let visible=layer.visible&&layer.opacity!=0;
        let children=if visible&&layer.group{branches(doc,Some(layer.id),depth+1)}else{vec![]};
        let adjust=if visible&&!layer.group{crate::effect::compiled(layer)}else{None};
        let program=if visible&&adjust.is_none(){compiled(layer)}else{None};
        let node=Node{layer,program,adjust,children,clips:vec![]};
        if layer.clip{
            if visible&&let Some(base)=rows.last_mut(){base.clips.push(node);}
        }else{rows.push(node);}
    }
    rows
}
impl Node<'_>{
    fn separate(&self)->bool{
        !self.clips.is_empty()&&self.layer.blend!=Blend::Normal&&self.program.as_ref().is_some_and(|p|!p.style().clipped_as_group)
    }
    fn extent(&self,d:&Document)->Rect{
        let l=self.layer;
        if !l.visible||l.opacity==0{return Rect::default()}
        if self.program.as_ref().is_some_and(|p|p.full_surface()||p.style().knockout!=Knockout::None&&!p.style().transparency_shapes){
            return Rect::new(0,0,d.width,d.height)
        }
        let raw=if l.group{self.inner_frame(d)}else{Reader::new(d,l,self.program.as_deref()).bounds()};
        if raw.is_empty(){return raw}
        let pad=self.program.as_ref().map_or(0,|p|p.extension());
        let x=raw.x.saturating_sub(pad);let y=raw.y.saturating_sub(pad);
        Rect::new(x,y,(raw.x+raw.width+pad).min(d.width)-x,(raw.y+raw.height+pad).min(d.height)-y)
    }
    fn inner_frame(&self,d:&Document)->Rect{
        if !self.layer.group{return Reader::new(d,self.layer,self.program.as_deref()).bounds()}
        let mut x=d.width;let mut y=d.height;let mut w=0;let mut h=0;
        for child in &self.children{
            let r=child.extent(d);if r.is_empty(){continue}
            x=x.min(r.x);y=y.min(r.y);
            w=w.max(r.x+r.width);h=h.max(r.y+r.height);
        }
        Rect::new(x,y,w.saturating_sub(x),h.saturating_sub(y))
    }
}
fn blank(r:Rect)->Local{Local{colors:vec![CLEAR;r.len()],lost:vec![0;r.len()]}}
fn tile(key:Coord)->Rect{Rect::new(key[0]*EDGE,key[1]*EDGE,EDGE,EDGE)}
type Entry=(LayerId,Coord,Arc<Local>);
struct Scene<'a>{doc:&'a Document,cache:RefCell<VecDeque<Entry>>}
fn at(r:Rect,i:usize)->(u32,u32,usize){
    let x=r.x+(i%r.width as usize)as u32;let y=r.y+(i/r.width as usize)as u32;
    (x,y,tiles::offset(x,y))
}
impl Scene<'_>{
    fn gather(&self,node:&Node<'_>,key:Coord,prefix:&dyn Fn(Rect)->Local)->Arc<Local>{
        let l=node.layer;
        {
            let mut recent=self.cache.borrow_mut();
            if let Some(i)=recent.iter().position(|(id,k,_)|*id==l.id&&*k==key){
                let entry=recent.remove(i).unwrap();let result=entry.2.clone();recent.push_front(entry);return result
            }
        }
        let r=tile(key);
        let mut out=blank(r);
        if l.group{self.scope(&node.children,r,&mut out,&blank);}
        else if let Some(raw)=l.pixels.tile(key){
            raw.copy_pixels(&mut out.colors);
        }
        if !node.clips.is_empty(){
            let underneath=node.separate().then(||prefix(r));
            let mut alpha=Vec::with_capacity(PIXELS);
            for (i,p)in out.colors.iter_mut().enumerate(){
                alpha.push(p[3]);p[3]=65535;
                if let Some(b)=&underneath{
                    let (x,y,_)=at(r,i);
                    *p=blend_at(b.colors[i],*p,65535,l.blend,x,y);
                }
            }
            // A clipping stack uses an opaque workspace. Its result gets
            // the base's original coverage exactly once, including antialiasing.
            let old_loss=std::mem::replace(&mut out.lost,vec![0;PIXELS]);
            self.scope(&node.clips,r,&mut out,&blank);
            for (i,p)in out.colors.iter_mut().enumerate(){
                p[3]=mul(p[3],alpha[i]);
                out.lost[i]=old_loss[i].saturating_add(mul(out.lost[i],alpha[i]));
            }
        }
        let item=Arc::new(out);
        let mut recent=self.cache.borrow_mut();
        if recent.len()>=64{recent.pop_back();}
        recent.push_front((l.id,key,item.clone()));item
    }
    fn scope(&self,rows:&[Node<'_>],r:Rect,area:&mut Local,seed:&dyn Fn(Rect)->Local){
        let entry=rows.iter().any(|n|n.program.as_ref().is_some_and(|p|p.style().knockout==Knockout::Shallow))
            .then(||area.colors.clone());
        let key=tiles::coord(r.x,r.y);
        for (pos,node)in rows.iter().enumerate(){
            let l=node.layer;
            if !l.visible||l.opacity==0||l.fill_opacity==0&&node.program.is_none(){continue}
            let prefix=|part:Rect|{
                let mut local=seed(part);
                self.scope(&rows[..pos],part,&mut local,seed);
                local
            };
            let read=|coord|self.gather(node,coord,&prefix);
            let bounds=||node.inner_frame(self.doc);
            let mut source=Reader::new(self.doc,l,node.program.as_deref());
            if let Some(op)=&node.adjust{
                let mut mask=source.mask(key,false);
                let scale=mul(l.opacity,l.fill_opacity);
                for (i,d)in area.colors.iter_mut().enumerate(){
                    if d[3]==0{continue}
                    let (x,y,k)=at(r,i);
                    *d=crate::effect::adjust_pixel(op,*d,mul(scale,mask.at(k)),l.blend,x,y);
                }
                continue
            }
            if l.group&&l.passthrough&&l.blend==Blend::Normal&&node.program.is_none()&&node.clips.is_empty()&&!l.clip{
                let scale=mul(l.opacity,l.fill_opacity);let mut mask=source.mask(key,false);
                let before=(scale!=65535||!mask.empty()).then(||(area.colors.clone(),area.lost.clone()));
                self.scope(&node.children,r,area,&prefix);
                if let Some((colors,holes))=before{
                    for (i,d)in area.colors.iter_mut().enumerate(){
                        let (_,_,k)=at(r,i);let amount=mul(scale,mask.at(k));
                        *d=interpolate(colors[i],*d,amount);
                        area.lost[i]=mul(area.lost[i],amount).saturating_add(mul(holes[i],!amount));
                    }
                }
                continue
            }
            if l.group||!node.clips.is_empty(){
                source.group=Some(&read);
                source.bounds_hint=Some(&bounds);
            }
            if let Some(program)=&node.program{
                if !program.full_surface()&&program.style().transparency_shapes&&source.empty_near(r,program.extension()){continue}
                let Ok(block)=program.prepare(&source,r)else{continue};
                let group=source.group.map(|get|get(key));
                let mut mask=source.mask(key,false);
                for (i,dst)in area.colors.iter_mut().enumerate(){
                    let (x,y,k)=at(r,i);
                    if x>=self.doc.width||y>=self.doc.height{continue}
                    let ap=Appearance{back:*dst,under:entry.as_ref().map_or(CLEAR,|p|p[i]),
                        fill:l.fill_opacity,opacity:l.opacity,mode:if node.separate(){Blend::Normal}else{l.blend},
                        coverage:mask.at(k),lost:group.as_ref().map_or(0,|b|b.lost[k])};
                    let s=program.composite(&block,x,y,ap);
                    area.lost[i]=mul(area.lost[i],!s.alpha).saturating_add(s.deep);
                    *dst=s.pixel;
                }
            }else{
                let group=source.group.map(|get|get(key));
                let pixels;
                let mut scratch=[CLEAR;SIDE];
                let (raw,base)=if let Some(b)=&group{(b.colors.as_slice(),0)}
                    else if let Some(t)=l.pixels.tile(key){
                        if r.height==1&&r.width<=EDGE-r.x%EDGE{
                            let start=tiles::offset(r.x,r.y);
                            (t.scan(start,&mut scratch[..r.width as usize]),start)
                        }else{
                            pixels=t.read_pixels();(pixels.as_ref(),0)
                        }
                    }else{continue};
                let scale=mul(l.opacity,l.fill_opacity);
                let mut mask=source.mask(key,false);
                for (i,dst)in area.colors.iter_mut().enumerate(){
                    let (x,y,k)=at(r,i);
                    let src=raw[k-base];let lost=group.as_ref().map_or(0,|b|b.lost[k]);
                    if src[3]==0&&lost==0{continue}
                    let amount=mul(scale,mask.at(k));let visible=mul(src[3],amount);
                    let deep=mul(lost,amount);
                    if deep!=0&&visible!=65535{
                        let retain=1.-(deep as f64/(!visible)as f64).min(1.);
                        dst[3]=(dst[3]as f64*retain).round()as u16;
                        if dst[3]==0{*dst=CLEAR}
                    }
                    area.lost[i]=mul(area.lost[i],!visible).saturating_add(deep);
                    if visible!=0{*dst=blend_at(*dst,src,amount,l.blend,x,y);}
                }
            }
        }
    }
}
pub(super) fn compose(doc:&Document,r:Rect)->Vec<Color>{
    let scene=Scene{doc,cache:RefCell::new(VecDeque::new())};
    let nodes=branches(doc,None,0);let mut out=blank(r);
    scene.scope(&nodes,r,&mut out,&blank);
    out.colors
}
