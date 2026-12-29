//! Input never waits for a raster job or for a GPU readback.
//! One writer owns the high-precision brush. All raw samples remain available
//! until acknowledgement, so a lost worker can restart from its input.
use std::{collections::VecDeque,sync::mpsc::{sync_channel,Receiver,SyncSender,TrySendError,TryRecvError},time::Instant};
use mousedraw_canvas::{Document,Editor,StrokeSpec,InkPoint,Tiles,Change,Tool,rgba8};
use mousedraw_ink::TipShape;
use crate::{View,timing::Timing};

struct Batch {
    id:u64, init:Option<Box<(Document,StrokeSpec)>>, offset:usize,
    points:Vec<InkPoint>, end:bool,
}
struct Packet {
    id:u64, ack:usize, pixels:Tiles, change:Change, sealed:Option<bool>,
    completed:Instant,
}
struct Lane {tx:SyncSender<Batch>,rx:Receiver<Packet>}
impl Lane{
    fn spawn()->Option<Self>{
        let (work,inbox)=sync_channel::<Batch>(2);
        let (out,ready)=sync_channel(2);
        std::thread::Builder::new().name("ink-raster".into()).spawn(move||{
            let mut active:Option<(u64,Editor)>=None;
            let mut dabs=Vec::new();
            while let Ok(batch)=inbox.recv(){
                if let Some(init)=batch.init {
                    let (doc,spec)=*init;
                    let mut editor=Editor::new(doc);
                    editor.take_change();
                    if !editor.begin(spec){break;}
                    active=Some((batch.id,editor));
                }
                let Some((id,editor))=&mut active else{continue;};
                if *id!=batch.id {continue;}
                let ack=batch.offset+batch.points.len();
                for point in batch.points {
                    dabs.clear();
                    editor.push_into(point,&mut dabs);
                }
                let sealed=batch.end.then(||editor.end());
                let packet=Packet{id:*id,ack,change:editor.take_change(),pixels:editor.doc().active_layer().pixels.clone(),sealed,completed:Instant::now()};
                if batch.end {active=None;}
                if out.send(packet).is_err(){return;}
            }
        }).ok()?;
        Some(Self{tx:work,rx:ready})
    }
}
struct Trail {
    id:u64, spec:StrokeSpec, points:Vec<InkPoint>, ack:usize, sent:usize,
    released:Option<Instant>,seal_sent:bool,
}
pub struct Paint {
    lane:Option<Lane>,
    trails:VecDeque<Trail>,
    serial:u64,
    /// Count of confirmed or in-flight samples, excluding prediction.
    pub committed:u64,
    pub peak_backlog:usize,
}
impl Default for Paint{
    fn default()->Self{Self{lane:Lane::spawn(),trails:VecDeque::new(),serial:0,committed:0,peak_backlog:0}}
}
impl Paint{
    pub fn start(&mut self,editor:&mut Editor,spec:StrokeSpec,point:InkPoint)->bool{
        if self.trails.is_empty(){
            if !editor.begin(spec.clone()){return false;}
        }else if self.trails.back().is_some_and(|t|t.released.is_none())||
            editor.doc().active_layer().alpha_lock&&spec.tool==Tool::Eraser {return false;}
        self.serial+=1;
        self.trails.push_back(Trail{id:self.serial,spec,points:vec![point],ack:0,sent:0,released:None,seal_sent:false});
        self.dispatch(editor);
        true
    }
    pub fn point(&mut self,editor:&mut Editor,point:InkPoint){
        let Some(t)=self.trails.back_mut() else{return;};
        if t.released.is_some(){return;}
        t.points.push(point);
        if t.points.len().saturating_sub(t.sent)>=16{self.dispatch(editor);}
    }
    pub fn release(&mut self,editor:&mut Editor,time:Instant){
        if let Some(t)=self.trails.back_mut(){t.released.get_or_insert(time);}
        self.dispatch(editor);
    }
    pub fn cancel(&mut self,editor:&mut Editor){
        if self.trails.back().is_some_and(|t|t.released.is_none()){
            self.trails.pop_back();
            if self.trails.is_empty(){editor.cancel();}
        }
    }
    pub fn busy(&self)->bool{!self.trails.is_empty()}
    pub fn backlog(&self)->usize{self.trails.iter().map(|t|t.points.len()-t.ack).sum()}
    fn disconnect(&mut self){
        self.lane=None;
        if let Some(t)=self.trails.front_mut(){t.ack=0;t.sent=0;t.seal_sent=false;}
    }
    fn dispatch(&mut self,editor:&Editor){
        self.peak_backlog=self.peak_backlog.max(self.backlog());
        let Some(lane)=&self.lane else{return;};
        let Some(t)=self.trails.front_mut()else{return;};
        if t.seal_sent || (t.sent==t.points.len()&&t.released.is_none()){return;}
        let end=t.released.is_some();
        let init=(t.sent==0).then(||Box::new((editor.snapshot().1,t.spec.clone())));
        let batch=Batch{id:t.id,init,points:t.points[t.sent..].to_vec(),offset:t.sent,end};
        match lane.tx.try_send(batch){
            Ok(())=>{t.sent=t.points.len();t.seal_sent=end;}
            Err(TrySendError::Full(_))=>{} // durable input still held by the producer
            Err(TrySendError::Disconnected(_))=>self.disconnect(),
        }
    }
    fn acknowledge(&mut self,editor:&mut Editor,timing:&mut Timing,p:Packet){
        let Some(t)=self.trails.front_mut() else{return;};
        if t.id!=p.id || p.ack<t.ack {return;}
        t.ack=p.ack;
        editor.raster_update(p.pixels,p.change,p.sealed);
        if p.sealed.is_some(){
            if let Some(up)=t.released{timing.commit.record(p.completed.saturating_duration_since(up));}
            self.committed+=1;
            self.trails.pop_front();
            if let Some(next)=self.trails.front(){
                let ok=editor.begin(next.spec.clone());
                debug_assert!(ok);
            }
        }
    }
    pub fn poll(&mut self,editor:&mut Editor,timing:&mut Timing){
        while let Some(lane)=&self.lane{
            match lane.rx.try_recv(){
                Ok(p)=>self.acknowledge(editor,timing,p),
                Err(TryRecvError::Empty)=>break,
                Err(TryRecvError::Disconnected)=>{self.disconnect();break;}
            }
        }
        if self.lane.is_none(){
            // A thread creation failure must not make the canvas read-only.
            while let Some(t)=self.trails.front_mut(){
                if t.sent==0{
                    editor.cancel();
                    editor.begin(t.spec.clone());
                }
                for &point in &t.points[t.sent..]{editor.push(point);}
                t.sent=t.points.len();t.ack=t.sent;
                if let Some(up)=t.released {
                    editor.end();timing.commit.record(up.elapsed());self.committed+=1;
                    self.trails.pop_front();
                    if let Some(next)=self.trails.front(){editor.begin(next.spec.clone());}
                }else{break;}
            }
        }
        self.dispatch(editor);
    }
    /// A flush is used only for deterministic tests, explicit lifecycle boundaries
    /// or actions requiring a complete document. Never called on normal pen-up.
    pub fn finish_all(&mut self,editor:&mut Editor,timing:&mut Timing){
        self.release(editor,Instant::now());
        while self.busy(){
            self.poll(editor,timing);
            if self.busy()&& let Some(lane)=&self.lane {
                match lane.rx.recv(){
                    Ok(p)=>self.acknowledge(editor,timing,p),
                    Err(_)=>self.disconnect()
                }
            }
        }
    }
    pub fn paint(&self,painter:&egui::Painter,view:&View,doc:&Document,prediction:bool,hz:f32){
        let layer=doc.active_layer();
        if layer.alpha_lock || layer.mask.is_some() || layer.clip || layer.blend!=mousedraw_canvas::Blend::Normal || doc.layers.iter().rev().find(|l|l.visible).is_none_or(|l|l.id!=doc.active){return;}
        for trail in &self.trails{
            let brush=&trail.spec.brush;
            if trail.spec.tool!=Tool::Brush||brush.shape!=TipShape::Round||brush.tip.is_some()||brush.texture.is_some()||
               brush.dual.is_some() || brush.ratio<0.97 || brush.grain>0. ||brush.scatter>0.|| brush.wetness>0. {continue;}
            let mut points=Vec::new();
            let ink=&trail.points;
            let mut rgba=rgba8(trail.spec.color);
            rgba[3]=(rgba[3] as f32*brush.opacity*(layer.opacity as f32/65535.)*(layer.fill_opacity as f32/65535.)).round() as u8;
            let make=|p:InkPoint|{
                let at=view.screen(egui::pos2(p.x,p.y));
                let pressure=p.pressure.clamp(0.,1.).powf(brush.pressure_curve);
                let size=if brush.pressure_size{brush.minimum_size+(1.-brush.minimum_size)*pressure}else{1.};
                let opacity=if brush.pressure_opacity{pressure}else{1.};
                mousedraw_preview::Point{x:at.x,y:at.y,radius:0.5*size*brush.size*view.zoom,opacity:opacity*brush.flow}
            };
            let start=trail.ack.saturating_sub(1);
            if trail.ack<ink.len(){points.extend(ink[start..].iter().copied().map(make));}
            if prediction && trail.released.is_none()&&ink.len()>=2 {
                let b=ink[ink.len()-1];let a=ink[ink.len()-2];
                let dt=b.time_us.saturating_sub(a.time_us);
                let delta=egui::vec2(b.x-a.x,b.y-a.y);
                if (1..=80000).contains(&dt)&&delta.length()>0.01 {
                    let scale=(500000./hz/dt as f32).min(brush.size.clamp(12.,48.)/delta.length());
                    if points.is_empty(){points.push(make(b));}
                    points.push(make(InkPoint{x:b.x+delta.x*scale,y:b.y+delta.y*scale,..b}));
                }
            }
            if !points.is_empty(){
                let draw=if trail.ack>0 {mousedraw_preview::paint_tail}else{mousedraw_preview::paint_clipped};
                draw(painter,&points,rgba,brush.hardness,view.corners(egui::Pos2::ZERO,view.size.to_pos2()));
            }
        }
    }
}
