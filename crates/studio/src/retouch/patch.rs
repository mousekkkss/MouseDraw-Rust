use super::*;
use jobs::{Job,Publication};
use mousedraw_filters::retouch::repair::{self,Repair,Method,Output};
use mousedraw_selection::{self as mask,Mode,Shape,Transform,Work};
use mousedraw_canvas::{Selection,rgba8,mul,tiles};

#[derive(Clone,Copy,PartialEq,Eq,Default,Debug)]
enum Style{Normal,#[default] Content,Pattern,Move,Extend}
impl Style{
    fn motion(self)->bool{matches!(self,Self::Move|Self::Extend)}
    fn title(self)->&'static str{match self{
        Self::Normal=>"正常",Self::Content=>"内容识别",Self::Pattern=>"使用图案",
        Self::Move=>"内容识别移动",Self::Extend=>"内容识别扩展",
    }}
}
struct Capture{
    stamp:Stamp,first:Pointer,origin:Pos2,points:Vec<[f32;2]>,mode:Option<Mode>,
}
struct Placement{
    stamp:Stamp,base:[f32;2],offset:[f32;2],scale:[f32;2],angle:f32,
    linked:bool,flip:[bool;2],
}
impl Placement{
    fn new(stamp:Stamp,base:[f32;2],offset:[f32;2])->Self{
        Self{stamp,base,offset,scale:[100.;2],angle:0.,linked:true,flip:[false;2]}
    }
    fn transform(&self)->Transform{
        Transform{center:self.base,offset:self.offset,
            scale:[0,1].map(|k|self.scale[k]*if self.flip[k]{-0.01}else{0.01}),radians:self.angle.to_radians()}
    }
    fn mapping(&self,destination:bool)->Map{
        let source=self.base.map(f64::from);
        let moved=[0,1].map(|k|source[k]+self.offset[k]as f64);
        if destination{
            Map{source,target:moved,angle:self.angle as f64,scale:self.scale.map(|n|n as f64/100.),flip:self.flip,..Default::default()}
        }else{Map{source:moved,target:source,..Default::default()}}
    }
}
struct Snapshot{
    bounds:[u32;4],image:egui::ColorImage,
}
#[derive(Default)]
pub(super) struct Patch{
    style:Style,mode:Option<Mode>,destination:bool,transparent:bool,immediate:bool,
    pub(super) opacity:Option<f32>,capture:Option<Capture>,place:Option<Placement>,
    hint:Option<Ticket<Snapshot>>,image:Option<([u32;4],TextureHandle)>,job:Option<Job>,
}
impl Patch{
    pub fn captured(&self)->bool{self.capture.is_some()}
    pub fn editing(&self)->bool{self.captured()||self.job.is_some()||self.place.is_some()}
    pub fn modal(&self)->bool{self.place.is_some()}
    pub fn busy(&self)->bool{self.hint.is_some()||self.job.is_some()}
    pub fn reset_image(&mut self){self.image=None;}
    fn clear_image(&mut self){
        if let Some(ticket)=self.hint.take(){ticket.cancel();}
        self.reset_image()
    }
    pub fn cancel(&mut self){
        if let Some(job)=self.job.take(){job.cancel()}
        self.clear_image();self.capture=None;self.place=None;
    }
    fn start_sample(&mut self,d:&Desk){
        self.clear_image();
        let Some(s)=d.editor.doc().selection.clone()else{return};
        let doc=d.editor.doc().clone();let h=d.retouch.healing.settings;
        self.hint=d.resources.queue().ok().and_then(|q|q.submit(Priority::Background,3<<20,move|ctx|{
            let bounds=s.bounds().ok_or("空选区")?;
            let [left,top,right,bottom]=bounds;
            let step=(right-left).max(bottom-top).div_ceil(256).max(1);
            let width=(right-left).div_ceil(step);let height=(bottom-top).div_ceil(step);
            let source=Reference::from_doc(&doc,doc.active,doc.edit_mask,h.range,h.ignore_adjust)?;
            let mut sample=Sampler::new(source,Map::default(),false)?.sparse();
            let mut bytes=Vec::with_capacity((width*height*4)as usize);
            for j in 0..height{
                ctx.checkpoint()?;
                let y=(top+j*step+step/2).min(bottom-1);
                for i in 0..width{
                    let x=(left+i*step+step/2).min(right-1);
                    let a=s.value(x,y);
                    let mut p=if a>0{sample.get(x as f64,y as f64)}else{[0;4]};
                    p[3]=mul(p[3],a);bytes.extend_from_slice(&rgba8(p));
                }
            }
            Ok(Snapshot{bounds,image:egui::ColorImage::from_rgba_unmultiplied([width as usize,height as usize],&bytes)})
        }).ok());
    }
    pub fn tick(&mut self,d:&mut Desk){
        if let Some(r)=self.hint.as_mut().and_then(Ticket::try_take){
            self.hint=None;
            if let Ok(s)=r{self.image=Some((s.bounds,d.context.load_texture("修补移动",s.image,egui::TextureOptions::LINEAR)));}
        }
        if let Some(r)=self.job.as_mut().and_then(|j|j.poll(d)){
            self.job=None;self.clear_image();
            d.message=r.err().unwrap_or_default();d.context.request_repaint();
        }
        if self.place.as_ref().is_some_and(|p|!p.stamp.valid(d))||self.capture.as_ref().is_some_and(|c|!c.stamp.valid(d)){
            self.cancel();d.input.last=None;d.message="修补目标已变化".into();
        }
    }
    fn start(&mut self,d:&mut Desk,p:Pointer,pos:Pos2){
        let a=d.point(p,pos);
        let selected=d.editor.doc().selection.as_ref().is_some_and(|s|s.value(a.x as u32,a.y as u32)>0);
        let mods=d.raw.modifiers;
        let mode=match (mods.shift,mods.alt){
            (true,true)=>Some(Mode::Intersect),(true,false)=>Some(Mode::Add),(false,true)=>Some(Mode::Subtract),
            _=>self.mode.or_else(||(!selected).then_some(Mode::Replace)),
        };
        if mode.is_none(){self.start_sample(d);}
        d.input.hover=Some(pos);d.input.last=Some(a);
        self.capture=Some(Capture{stamp:Stamp::new(d),first:p,origin:pos,points:vec![[a.x,a.y]],mode});
    }
    fn close_lasso(&mut self,d:&Desk,points:Vec<[f32;2]>,mode:Mode)->Result<(),String>{
        if points.len()<3{return Err("请圈出修补区域，或拖动已有选区".into())}
        self.job=Some(Job::submit(d,"修补选区",move|doc,budget,ctx|{
            let work=Work::new(ctx,budget);
            let shape=mask::rasterize(doc.dimensions(),&Shape::Polygon(points),true,work)?;
            let next=mask::combine(doc.selection.as_ref(),&shape,mode,work.reserve(shape.bytes())?)?;
            Ok(Publication::Select(next.bounds().map(|_|next)))
        })?);Ok(())
    }
    fn complete(&mut self,d:&Desk,c:Capture)->Result<(),String>{
        if !c.stamp.valid(d){return Err("修补目标已变化".into())}
        if let Some(mode)=c.mode{return self.close_lasso(d,c.points,mode)}
        let at=c.points[0];let final_point=*c.points.last().unwrap();
        let offset=[0,1].map(|k|(final_point[k]-at[k]).round());
        if offset==[0.,0.]&&self.style!=Style::Pattern{self.clear_image();return Ok(())}
        let placement=Placement::new(c.stamp,at,offset);
        if self.style.motion()&&!self.immediate{self.place=Some(placement);Ok(())}
        else{self.submit(d,placement)}
    }
    fn submit(&mut self,d:&Desk,p:Placement)->Result<(),String>{
        if !p.stamp.valid(d){return Err("请重新选择修补区域".into())}
        let s=self.style;
        let destination=s.motion()||self.destination&&s!=Style::Pattern;
        let mut options=d.retouch.healing.settings;
        options.opacity=(self.opacity.unwrap_or(100.)*655.35).round()as u16;
        // A move can repair the source at full strength before blending
        // the destination. A transparent placement must do neither.
        if options.opacity==0{self.clear_image();return Ok(())}
        options.texture_only=self.transparent&&s==Style::Normal;
        options.output=Output::Current;
        options.map=p.mapping(destination);
        options.method=if s==Style::Content{Method::Guided}else{Method::Manual};
        let pattern=if s==Style::Pattern{
            let (source,map)=d.retouch.healing.pattern_source(d,p.base.map(f64::from))?;
            options.map=map;Some(source)
        }else{None};
        let transform=p.transform();
        let label=if s.motion(){s.title()}else{"修补工具"};
        self.job=Some(Job::submit(d,label,move|doc,budget,ctx|{
            let selected=doc.selection.as_ref().ok_or("请先圈出修补区域")?;
            let target=if destination{mask::transform(selected,transform,Work::new(ctx,budget))?}else{selected.clone()};
            patch(doc,&target,options,pattern,s,destination,budget,ctx)
        })?);
        self.clear_image();Ok(())
    }
}
fn patch(doc:Document,target:&Selection,mut o:Repair,pattern:Option<Reference>,style:Style,destination:bool,budget:usize,ctx:&mousedraw_workset::Context)->Result<Publication,String>{
    let bytes=budget.saturating_sub(target.bytes());
    let manual=if let Some(r)=pattern{Some(r)}else if o.method==Method::Manual{
        Some(Reference::from_doc(&doc,doc.active,doc.edit_mask,o.range,o.ignore_adjust)?)
    }else{None};
    let mut base=doc.clone();
    let mut under=None;
    let mut available=bytes;
    if style==Style::Move{
        let source=doc.selection.as_ref().ok_or("请先圈出要移动的对象")?;
        let vacant=mask::combine(Some(source),target,Mode::Subtract,Work::new(ctx,bytes))?;
        if vacant.bounds().is_some(){
            let mut background=Repair{method:Method::Content,opacity:65535,blend:Blend::Normal,..o};
            background.texture_only=false;
            let allowed={let mut v=source.clone();v.invert();v};
            let filled=repair::solve(&doc,background,&vacant,Some(&allowed),None,bytes.saturating_sub(vacant.bytes()+allowed.bytes()),ctx)?;
            let mask=doc.edit_mask;*base.active_mut().plane_mut(mask)=filled.pixels;
            available=bytes.saturating_sub(filled.dirty.len()*tiles::BYTES);
            under=Some(filled.dirty);
        }
    }
    if style.motion(){o.texture_only=false;}
    let mut out=repair::solve(&base,o,target,None,manual,available,ctx)?;
    if let Some(dirty)=under{out.dirty.extend(dirty);}
    Ok(Publication::Patch(out,destination.then(||target.clone())))
}
impl Desk{
    pub(super) fn patch_pointer(&mut self,p:Pointer,pos:Pos2)->bool{
        if let Some(c)=&self.retouch.patch.capture{
            let (first,start)=(c.first,c.origin);
            if (first.id,first.source)!=(p.id,p.source){
                if first.source==Source::Finger&&p.phase==Phase::Down{
                    self.retouch_interrupt();
                    if p.source==Source::Finger{self.gesture(first,start);self.gesture(p,pos);return true}
                    return false
                }
                return true
            }
            if matches!(p.phase,Phase::Cancel|Phase::Leave){self.retouch_interrupt();return true}
            if !matches!(p.phase,Phase::Move|Phase::Up){return true}
            let raw=self.point(p,pos);self.input.hover=Some(pos);
            let c=self.retouch.patch.capture.as_mut().unwrap();
            if c.mode.is_none(){c.points.truncate(1);}
            let last=c.points.last().unwrap();
            if p.phase==Phase::Up||c.mode.is_none()||(raw.x-last[0]).hypot(raw.y-last[1])*self.view.zoom>=0.5{
                if c.points.len()>=32768{self.retouch_interrupt();self.message="修补轮廓过长，请分段添加选区".into();return true}
                c.points.push([raw.x,raw.y]);
            }
            self.input.last=Some(raw);
            if p.phase==Phase::Up{
                self.input.last=None;let mut patch=std::mem::take(&mut self.retouch.patch);
                let captured=patch.capture.take().unwrap();
                if let Err(e)=patch.complete(self,captured){self.message=e;patch.clear_image();}
                self.retouch.patch=patch;
            }
            self.context.request_repaint();return true
        }
        if p.phase!=Phase::Down||!self.in_canvas(pos)||!self.view.hit(pos)||self.input.space||self.input.contact.is_some()
            ||self.input.turn_tool||self.input.pan_tool||self.input.zoom_tool||self.input.picker||p.buttons&6!=0
            ||p.source==Source::Finger&&!self.finger_paint{return false}
        if self.retouch.editing()||self.retouch.modal()||self.selections.busy()||self.paths.busy(){return true}
        if self.editor.drawing()||self.paint.busy(){self.finish_ink();}
        let mut patch=std::mem::take(&mut self.retouch.patch);patch.start(self,p,pos);self.retouch.patch=patch;
        self.message.clear();true
    }
}
mod ui;
#[cfg(test)]
mod tests{
    use super::*;
    use mousedraw_canvas::Depth;
    #[test]
    fn zero_opacity_moves_never_queue_source_repair_or_a_replacement(){
        let mut d=Desk::new(Default::default(),true,None);
        let mut doc=Document::new(64,32,Depth::Sixteen).unwrap();
        doc.selection=Some(Selection::rectangle(doc.dimensions(),[4,5],[16,22]));
        doc.active_mut().pixels.row_mut(4,5,16).fill([9654,48102,14980,65535]);
        d.editor=mousedraw_canvas::Editor::new(doc);
        d.gallery.open=false;
        let mut p=Patch{style:Style::Move,opacity:Some(0.),..Default::default()};
        let target=Placement::new(Stamp::new(&d),[4.,5.],[30.,0.]);
        p.submit(&d,target).unwrap();
        assert!(!p.busy()&&!p.editing()&&!d.editor.can_undo());
        assert_eq!(d.editor.doc().active_layer().pixels.pixel(4,5),[9654,48102,14980,65535]);
    }
    #[test]
    fn destination_patch_and_selection_move_together_without_touching_donor(){
        let mut d=Document::new(109,34,Depth::Sixteen).unwrap();
        let blue=[1158,5503,61448,65535];let brown=[33863,11716,2292,65535];
        for y in 0..34{
            d.active_mut().pixels.row_mut(0,y,109).fill(brown);
            if (7..21).contains(&y){d.active_mut().pixels.row_mut(12,y,109)[..11].fill(blue);}
        }
        let region=Selection::rectangle(d.dimensions(),[12,7],[23,21]);
        let target=Selection::rectangle(d.dimensions(),[62,7],[73,21]);
        d.selection=Some(region);
        let o=Repair{method:Method::Manual,replace:true,range:Range::Current,map:Map{target:[50.,0.],..Map::default()},..Default::default()};
        let r=patch(d,&target,o,None,Style::Normal,true,32<<20,&mousedraw_workset::Context::standalone()).unwrap();
        let Publication::Patch(p,Some(s))=r else{panic!("retouch destination missing")};
        assert_eq!(p.pixels.pixel(67,10),blue);assert_eq!(p.pixels.pixel(16,15),blue);
        assert_eq!(p.pixels.pixel(92,10),brown);assert!(s.same(&target));
    }
}
