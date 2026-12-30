//! Preserve the anchor under both fingers even on a mirrored, rotated view.
//! Pointer ownership stays with this transform until the last finger rises.
use super::*;
use tx::{Pt,sub,add,mix,scale};
use frame::{angle,len,axis,local};

impl Begin {
    pub(super) fn enqueue(&mut self,p:Pointer,pos:Pos2){
        if self.commit||matches!(p.phase,Phase::Hover){return;}
        if p.phase!=Phase::Down&&self.input.is_empty(){return;}
        // These positions describe an absolute transform, never ink samples.
        if p.phase==Phase::Move{
            for (old,screen) in self.input.iter_mut().rev(){
                if old.phase!=Phase::Move{break;}
                if (old.id,old.source)==(p.id,p.source){*old=p;*screen=pos;return;}
            }
        }
        if self.input.len()>=64{
            // Keep a bounded queue even if a slow range lookup spans many taps.
            if let Some(i)=self.input.iter().rposition(|(v,_)|matches!(v.phase,Phase::Up|Phase::Cancel)){
                self.input.drain(..=i);
            }else{self.input.clear();}
        }
        self.input.push((p,pos));
    }
}
pub(super) struct Pair{
    id:u64,first:[Pt;2],now:[Pt;2],
}
impl Drag{
    pub(super) fn owns(&self,p:Pointer)->bool{
        self.owner==(p.source,p.id)||p.source==Source::Finger&&self.second.as_ref().is_some_and(|q|q.id==p.id)
    }
}
impl Pair{
    fn transform(&self,base:&Frame)->Frame{
        let [a,b]=self.first;
        let [c,d]=self.now;
        let distance=len(sub(b,a));
        if distance<1e-7{return base.clone();}
        let speed=(len(sub(d,c))/distance).clamp(0.005,200.);
        let radians=angle(sub(d,c))-angle(sub(b,a));
        let initial=mix(a,b,0.5);
        let target=mix(c,d,0.5);
        let map=|p|add(target,axis(scale(sub(p,initial),speed),radians));
        let mut out=base.clone();
        match out.mode{
            Mode::Free=>{
                let f=&mut out.affine;
                let pivot=local(f.pivot,out.rect);
                let dest=map(f.matrix(out.rect).map(pivot));
                f.shift=sub(dest,pivot);
                f.size=scale(f.size,speed);
                f.turn+=radians.to_degrees();
                f.normalize();
            }
            Mode::Corner|Mode::Distort=>out.corners=out.corners.map(map),
            Mode::Planes|Mode::Grid=>for p in &mut out.grid.destination{*p=map(*p);},
            Mode::Puppet=>{
                let affine=tx::Matrix::translation(scale(initial,-1.)).then(tx::Matrix::scale([speed;2]))
                    .then(tx::Matrix::rotation(radians)).then(tx::Matrix::translation(target));
                out.puppet_map(affine);
            }
        }
        out
    }
}
fn handle_point(base:&Frame,h:Handle)->Option<Pt>{
    Some(match h{
        Handle::Pivot=>base.affine.matrix(base.rect).map(local(base.affine.pivot,base.rect)),
        Handle::Scale(i)=>base.affine.matrix(base.rect).map(local(*frame::HANDLES.get(i)?,base.rect)),
        Handle::Corner(i)=>*base.corners.get(i)?,
        Handle::Edge(i)=>mix(base.corners[i],base.corners[(i+1)%4],0.5),
        Handle::Node(i)=>*base.grid.destination.get(i)?,
        Handle::Pin(i)=>base.pins.get(i)?.target,
        _=>return None,
    })
}
impl Desk{
    pub(super) fn drag_transform(&mut self,s:&mut Session,at:Pt){
        let Some(drag)=s.drag.as_mut()else{return;};
        drag.last=at;
        let mods=s.strip.modifiers(self.creative_active(),s.frame.mode,s.options.scope,self.transform_modifiers());
        let displacement=sub(at,drag.origin);
        let mut pointer=at;
        let moved=len(displacement)*f64::from(self.view.zoom)>0.25;
        if moved&&!mods.constrain&&let Some(start)=handle_point(&drag.base,drag.handle){
            let goal=add(start,displacement);
            let corrected=pt(self.snap_layout(pos(goal),Some(pos(start))));
            pointer=add(drag.origin,sub(corrected,start));
        }
        let mut next=if moved{drag.base.drag(drag.handle,drag.origin,pointer,mods)}else{drag.base.clone()};
        if moved&&drag.handle==Handle::Translate{
            if !mods.constrain{
                let [x,y,r,b]=tx::bbox(next.quad());
                let rect=Rect::from_min_max(pos([x,y]),pos([r,b]));
                let offset=if s.options.scope==Scope::Selection||self.editor.doc().selection.is_some(){
                    self.snap_bounds(rect,true)
                }else{self.snap_rect(rect)};
                if offset!=Vec2::ZERO{next.translate([offset.x as f64,offset.y as f64]);}
            }
            if next.mode==Mode::Free&&self.geometry.settings.integer{
                // A preceding pinch may have left the pivot on a fractional
                // coordinate. Quantize only the new one-finger displacement.
                let base=drag.base.affine.shift;
                next.affine.shift=add(base,sub(next.affine.shift,base).map(f64::round));
            }
        }
        if s.frame!=next{s.frame=next;s.changed(self.now);}
    }
    pub(super) fn drag_pointer(&mut self,s:&mut Session,p:Pointer,at:Pt,screen:Pos2)->bool{
        let Some(drag)=s.drag.as_mut()else{return false;};
        let main=drag.owner==(p.source,p.id);
        if !main&&drag.owner.0==Source::Finger&&p.source==Source::Finger&&p.phase==Phase::Down
            &&drag.second.is_none()&&len(sub(drag.last,at))*f64::from(self.view.zoom)>3.{
            let first=[drag.last,at];
            // A near-simultaneous two-finger pinch must not leave a new
            // anchor at the first contact. Keep existing or dragged pins.
            let provisional=matches!(drag.handle,Handle::Pin(_))&&drag.base.pins.len()>drag.original.pins.len()
                &&drag.press.is_some_and(|(_,start)|p.time_us.saturating_sub(start)<=250_000);
            if provisional{s.frame=drag.original.clone();s.selected=None;}
            drag.press=None;
            drag.base=s.frame.clone();
            drag.second=Some(Pair{id:p.id,first,now:first});
            s.last_click=None;
            if provisional{s.changed(self.now);}
            return false;
        }
        if !matches!(p.phase,Phase::Move|Phase::Up){return false;}
        if let Some(pair)=drag.second.as_mut(){
            if !main&&(p.source!=Source::Finger||p.id!=pair.id){return false;}
            pair.now[usize::from(!main)]=at;
            let next=pair.transform(&drag.base);
            if p.phase==Phase::Up{
                if main{drag.owner=(Source::Finger,pair.id);}
                drag.origin=pair.now[usize::from(main)];
                drag.last=drag.origin;
                drag.handle=Handle::Translate;
                drag.base=next.clone();
                drag.second=None;
            }
            if s.frame!=next{s.frame=next;s.changed(self.now);}
            self.timing.transform();
            return false;
        }
        if !main{return false;}
        if drag.press.is_some_and(|(down,start)|down.distance(screen)>=6.||p.time_us.saturating_sub(start)>340_000){
            drag.press=None;
        }
        self.drag_transform(s,at);
        self.input.hover=Some(screen);
        self.timing.transform();
        if p.phase==Phase::Up{
            if let Some(d)=s.drag.take(){
                // Confirm only on the second release. Its press might be
                // the start of a drag, a pinch, or a cancelled touch.
                if let Some((down,start))=d.press&&d.handle==Handle::Translate&&s.frame==d.original&&!s.move_tool{
                    let previous=s.last_click.replace((p.source,screen,p.time_us));
                    if previous.is_some_and(|(source,at,end)|source==p.source&&at.distance(down)<6.
                        &&start.checked_sub(end).is_some_and(|delay|delay<340_000)){
                        return true;
                    }
                }else{s.last_click=None;}
                s.remember(d.original);
            }
            return s.move_tool;
        }
        false
    }
    pub(crate) fn straighten_canvas(&mut self,degrees:f64)->bool{
        if !degrees.is_finite()||degrees.abs()>360.||degrees.abs()<1e-7||self.edits.modal()||!self.selection_finish(){
            return false;
        }
        let kernel=self.geometry.settings.kernel;
        self.edit_pixels("按标尺角度校正画布",move |doc,w|{
            let [x,y]=doc.dimensions().map(f64::from);
            let a=degrees.to_radians();
            let (sn,cs)=a.sin_cos();
            let span=[cs.abs()*x+sn.abs()*y,cs.abs()*y+sn.abs()*x];
            let output=span.map(|v|(v-1e-8).ceil().max(1.) as u32);
            let center=tx::center(tx::canvas(output));
            let source=tx::rectangle(tx::canvas(output)).map(|p|add([x*0.5,y*0.5],axis(sub(p,center),-a)));
            crop::Frame{source,output,kernel,dpi:doc.dpi,retain:true,extension:None,flatten_text:false}.apply(doc,w)
        });
        self.edits.busy()
    }
}
