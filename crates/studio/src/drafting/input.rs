use super::*;

fn moved_tangent(original:&Draft,i:usize,right:bool,delta:Vec2)->Vec2{
    original.tangent(i)+if right{delta}else{-delta}
}

impl Draft{
    fn remember(&mut self,sample:InkPoint){
        // Preserve intermediate pressure changes, including stationary ones.
        // Bound per-sheet memory for very long pen holds.
        const LIMIT:usize=512;
        if self.sensors.len()==LIMIT{
            let mut i=0;
            self.sensors.retain(|_|{i+=1;i%2==1});
        }
        self.sensors.push(sample);
    }
    fn drag(&mut self,grab:&Grab,mode:Shape,raw:InkPoint,pixel:f32){
        let old=&grab.before;
        let q=pos2(raw.x,raw.y);
        let delta=q-grab.start;
        match grab.kind{
            Control::New=>{
                if matches!(mode,Shape::Pen|Shape::Path){
                    if let Some(node)=self.nodes.last_mut(){
                        node.smooth=grab.dragged;
                        node.handle=grab.dragged.then_some(delta);
                    }
                }else{
                    self.remember(raw);
                    match mode{
                        Shape::Rectangle=>self.block=Some(Block::new(grab.start,q)),
                        Shape::Line|Shape::Arc=>self.bow=Some(Bow{a:grab.start,b:q,rise:0.}),
                        Shape::Circle=>self.ring=Some(Ring{center:grab.start,rim:q}),
                        _=>{}
                    }
                }
            }
            Control::Node(i)=>self.nodes[i].at=old.nodes[i].at+delta,
            Control::Handle(i,right)=>{
                let handle=moved_tangent(old,i,right,delta);
                self.nodes[i].handle=Some(handle);
                self.nodes[i].smooth=true;
            }
            Control::Block(i)=>self.block=old.block.map(|b|b.drag(i,delta,pixel)),
            Control::Bow(i)=>self.bow=old.bow.map(|b|b.drag(i,delta)),
            Control::Ring(i)=>self.ring=old.ring.map(|r|r.drag(i,delta)),
            Control::Curve(i)=>{
                let span=old.span(i);
                let limit=span.a.distance(span.b).max(pixel)*2.;
                self.nodes[i].rise=span.drag(2,delta).rise.clamp(-limit,limit);
            }
            Control::Move=>{
                if let Some(b)=old.bow{self.bow=Some(Bow{a:b.a+delta,b:b.b+delta,..b});}
                for (a,b) in self.nodes.iter_mut().zip(&old.nodes){a.at=b.at+delta;}
            }
            _=>{}
        }
    }
    fn valid(&self,pixel:f32)->bool{
        let min=(pixel*0.5).max(0.001);
        self.block.is_none_or(|b|b.size.x>=min&&b.size.y>=min)&&
            self.bow.is_none_or(|b|b.a.distance(b.b)>=min)&&
            self.ring.is_none_or(|r|r.center.distance(r.rim)>=min)
    }
}

impl Desk{
    pub(crate) fn drafting_begin(&mut self,p:Pointer,pos:Pos2)->bool{
        let Some(mode)=self.drafting.shape()else{return false;};
        if !self.input.ink_tool()||self.input.contact.is_some(){return false;}
        self.drafting_sync();
        let hit=self.drafting.hit(&self.view,mode,pos);
        if p.source==Source::Finger&&!hit.is_some_and(Control::button){return false;}
        let kind=hit.unwrap_or(Control::New);
        let mut raw=self.point(p,pos);
        let start=pos2(raw.x,raw.y);
        let d=&mut self.drafting.sheet.draft;
        if kind==Control::New{
            if d.locked||!self.view.hit(pos){return false;}
            if matches!(mode,Shape::Pen|Shape::Path){
                if d.closed{self.message="点“打开”可继续添加节点".into();return true;}
                if d.nodes.len()>=MAX_NODES{self.message="这条路径已达到节点上限".into();return true;}
            }
        }
        let grab=Grab{source:p.source,id:p.id,kind,start,before:d.clone(),dragged:false};
        if kind==Control::New{
            if matches!(mode,Shape::Pen|Shape::Path){
                d.nodes.push(Knot::new(start));
                if let Some(last)=d.sensors.last(){raw.time_us=raw.time_us.max(last.time_us.saturating_add(1));}
                d.sensors.push(raw);
            }else{
                *d=Draft::default();
                d.drag(&grab,mode,raw,1./self.view.zoom);
            }
        }
        self.drafting.grab=Some(grab);
        self.input.hover=None;
        self.raw.events.push(egui::Event::PointerGone);
        self.timing.control();
        self.context.request_repaint();
        true
    }

    pub(crate) fn drafting_move(&mut self,p:Pointer,pos:Pos2){
        self.drafting_sync();
        let Some(mode)=self.drafting.shape()else{return;};
        let Some(mut grab)=self.drafting.grab.take()else{return;};
        if (grab.source,grab.id)!=(p.source,p.id){
            self.drafting.grab=Some(grab);
            return;
        }
        self.context.request_repaint();
        if p.phase==Phase::Cancel||!pos.is_finite(){
            self.drafting.sheet.draft=grab.before;
            return;
        }
        if !matches!(p.phase,Phase::Move|Phase::Up){
            self.drafting.grab=Some(grab);
            return;
        }
        let mut raw=self.point(p,pos);
        let pixel=1./self.view.zoom;
        let end=pos2(raw.x,raw.y);
        grab.dragged|=end.distance_sq(grab.start)>(3.2*pixel).powi(2);
        let sheet=&mut self.drafting.sheet;
        if (p.pressure<=0.||!p.pressure.is_finite())&&let Some(last)=sheet.draft.sensors.last(){
            raw.pressure=last.pressure;
        }
        if grab.dragged&&!grab.kind.button(){
            sheet.draft.drag(&grab,mode,raw,pixel);
        }
        self.timing.control();
        if p.phase==Phase::Move{
            self.drafting.grab=Some(grab);
            return;
        }
        if grab.kind.button()&&grab.dragged||!grab.kind.button()&&!sheet.draft.valid(pixel){
            sheet.draft=grab.before;
            return;
        }
        match grab.kind{
            Control::Lock=>sheet.draft.locked=!sheet.draft.locked,
            Control::Close=>sheet.draft.closed=!sheet.draft.closed,
            Control::Node(i) if !grab.dragged=>{
                let n=&mut sheet.draft.nodes[i];
                n.smooth=!n.smooth;
                n.handle=None;
            }
            Control::Curve(i) if !grab.dragged=>sheet.draft.nodes[i].rise=0.,
            Control::Undo|Control::Redo=>{self.drafting_step(grab.kind==Control::Redo);return;}
            Control::Stamp|Control::Done=>{
                if mode==Shape::Pen||sheet.draft.nodes.len()==1{
                    sheet.replace(Draft::default());
                }else{
                    self.drafting_stamp(grab.kind==Control::Done);
                }
                return;
            }
            _=>{}
        }
        let result=std::mem::replace(&mut sheet.draft,grab.before);
        sheet.replace(result);
    }

    /// The projected points, not the control layout, are passed to the normal
    /// ink and replay machinery. Intermediate points retain sensor timing.
    pub(crate) fn drafting_point(&mut self,p:Pointer,pos:Pos2)->InkPoint{
        if p.phase==Phase::Down{
            self.drafting.follow=None;
            if self.drafting.pen_locked(){
                let raw=self.point(p,pos);
                let d=&self.drafting.sheet.draft;
                let tolerance=(0.18/self.view.zoom).min(0.18);
                let path=d.points(tolerance);
                if let Some((track,down))=track::Track::start(&path,d.closed,raw,1./self.view.zoom){
                    self.drafting.follow=Some(track);
                    return down;
                }
            }
        }else if let Some(mut track)=self.drafting.follow.take(){
            let raw=self.point(p,pos);
            let q=track.update(raw,|point|self.ruler_intermediate(point));
            if p.phase==Phase::Move{self.drafting.follow=Some(track);}
            return q;
        }
        self.guided_ink(p,pos)
    }
}
