//! Only immutable input packets cross the UI/worker boundary. Later strokes
//! sample a fresh copy of the previous commit, never its mid-stroke preview.
use super::*;
use crate::gesture::Barrel;

#[derive(Clone)]
pub(super) enum SourceSpec {
    None,
    Fixed(Reference),
    Live{layer:u64,mask:bool,range:Range,ignore:bool},
}
impl SourceSpec{
    pub(super) fn anchor(s:&Sources,a:&Anchor)->Self{
        if let Some(fixed)=&a.fixed{Self::Fixed(fixed.clone())}
        else{Self::Live{layer:a.layer,mask:a.mask,range:s.range,ignore:s.ignore}}
    }
    pub(super) fn read(self,doc:&Document)->Result<Option<Reference>,String>{
        match self{
            Self::None=>Ok(None),
            Self::Fixed(r)=>Ok(Some(r)),
            Self::Live{layer,mask,range,ignore}=>Reference::from_doc(doc,layer,mask,range,ignore).map(Some),
        }
    }
}
struct Track{
    first:Pointer,origin:Pos2,map:Map,recipe:Option<(Recipe,SourceSpec)>,points:VecDeque<InkPoint>,
    up:Option<InkPoint>,count:usize,
}
impl Track{
    fn prepare(d:&mut Desk,kind:Kind,first:Pointer,origin:Pos2,raw:InkPoint)->Result<Self,String>{
        let start=[raw.x as f64,raw.y as f64];
        let tip=&d.retouch.tips[tip_index(d.input.extra.unwrap_or(275))];
        let mut recipe=Recipe::new(kind,tip.brush(d));
        recipe.strength=tip.amount*0.01;
        recipe.blend=d.retouch.blend;
        recipe.seed=first.time_us.wrapping_add(first.id.rotate_left(7));
        let source=match kind{
            Kind::Spot|Kind::Heal=>healing::prepare(d,&mut recipe,start)?,
            Kind::Clone=>{
                let s=&mut d.retouch.sources;
                let a=s.active().ok_or("请按 Alt 点按画布，或使用取样按钮选定来源")?;
                recipe.map=a.transform(s.aligned,start);
                let spec=SourceSpec::anchor(s,a);
                if s.aligned&&let Some(a)=&mut s.slots[s.index]{a.destination.get_or_insert(start);}
                spec
            }
            Kind::Pattern=>{
                let pattern=d.current_pattern().ok_or("请先选择图案")?;
                let t=&d.retouch.pattern;
                recipe.smooth=t.smooth;
                recipe.impression=t.impression;
                recipe.map=Map{angle:t.angle,scale:[t.scale*0.01;2],..Map::default()};
                if !t.aligned{
                    recipe.map.target=start;recipe.map.source=[pattern.width as f64*0.5,pattern.height as f64*0.5];
                }
                SourceSpec::Fixed(Reference::pattern(pattern.pixels,[pattern.width,pattern.height])?)
            }
            _=>SourceSpec::None,
        };
        Ok(Self{first,origin,map:recipe.map,recipe:Some((recipe,source)),points:VecDeque::from([raw]),up:None,count:1})
    }
}
enum Frame{
    Partial(Box<Session>,Change,Document),
    Final(Change,Result<Document,String>,&'static str)
}
#[derive(Default)]
pub(super) struct Pipeline{
    stamp:Option<Stamp>,queue:VecDeque<Track>,
    session:Option<Box<Session>>,task:Option<Ticket<Frame>>,
    pub(super) preview:Option<Document>,dirty:Change,
}
impl Pipeline{
    pub(super) fn start(&self)->Option<Pos2>{self.queue.back().filter(|t|t.up.is_none()).map(|t|t.origin)}
    pub(super) fn active_map(&self)->Option<Map>{self.queue.back().filter(|t|t.up.is_none()).map(|t|t.map)}
    pub(super) fn captured(&self)->bool{self.queue.back().is_some_and(|t|t.up.is_none())}
    pub(super) fn editing(&self)->bool{!self.queue.is_empty()}
    pub(super) fn busy(&self)->bool{self.task.is_some()||self.queue.front().is_some_and(|t|!t.points.is_empty()||t.up.is_some())}
    pub(super) fn abort(&mut self)->Change{
        if let Some(job)=self.task.take(){job.cancel()}
        let changed=std::mem::take(&mut self.dirty);
        *self=Self::default();changed
    }
    fn commit(&mut self,d:&mut Desk,frame:Frame)->Result<(),String>{
        match frame{
            Frame::Partial(session,change,preview)=>{
                self.session=Some(session);
                self.preview=Some(preview);
                d.projection.invalidate(change.clone());self.dirty.merge(change);
            }
            Frame::Final(change,output,label)=>{
                self.dirty.merge(change);
                self.preview=None;
                d.projection.invalidate(self.dirty.clone());
                match output{
                    Ok(out)=>{
                        let pixels=if out.edit_mask{out.active_layer().mask.clone().ok_or("目标蒙版已取消")?}
                            else{out.active_layer().pixels.clone()};
                        let Change::Tiles(keys)=std::mem::take(&mut self.dirty)else{return Err("修饰笔迹没有有效区域".into())};
                        d.editor.edit_plane(label,pixels,keys)?;
                        d.after_history();
                    }
                    Err(e)=>{d.message=e;}
                }
                self.dirty=Change::None;
                self.queue.pop_front();
                self.stamp=(!self.queue.is_empty()).then(||Stamp::new(d));
            }
        }
        d.context.request_repaint();Ok(())
    }
    pub(super) fn tick(&mut self,d:&mut Desk)->Result<(),String>{
        if self.queue.is_empty(){return Ok(())}
        if self.stamp.as_ref().is_none_or(|s|!s.valid(d)){return Err("画布、选区或目标图层已变化，已取消未提交的修饰".into())}
        if let Some(frame)=self.task.as_mut().and_then(Ticket::try_take){
            self.task=None;self.commit(d,frame?)?;
        }
        if self.task.is_some(){return Ok(())}
        let Some(first)=self.queue.front_mut()else{return Ok(())};
        if first.points.is_empty()&&first.up.is_none(){return Ok(())}
        let init=first.recipe.take().map(|r|(d.editor.doc().clone(),r));
        let previous=self.session.take();
        let count=first.points.len().min(32);
        let points=first.points.drain(..count).collect::<Vec<_>>();
        let up=if first.points.is_empty(){first.up}else{None};
        let budget=(d.resources.limits.bytes()/4).clamp(24<<20,160<<20);
        self.task=Some(d.resources.queue()?.submit(Priority::Interactive,budget,move|ctx|{
            let mut session=match init{
                Some((doc,(recipe,source)))=>{
                    let reference=source.read(&doc)?;
                    Box::new(Session::new(doc,recipe,reference,budget)?)
                }
                None=>previous.ok_or("修饰笔迹已取消")?,
            };
            let change=session.advance(&points,up,ctx)?;
            if up.is_some(){let label=session.name();Ok(Frame::Final(change,session.finish(),label))}
            else{let preview=session.preview();Ok(Frame::Partial(session,change,preview))}
        })?);
        Ok(())
    }
}
impl Desk{
    fn cancel_last_track(&mut self){
        if self.retouch.painting.queue.len()>1{
            self.retouch.painting.queue.pop_back();self.input.last=None;
        }else{self.retouch_interrupt();}
    }
    pub fn retouch_pointer(&mut self,p:Pointer,pos:Pos2)->bool{
        if self.retouch.sample_drag.is_some(){return self.clone_anchor_pointer(p,pos)}
        if self.retouch.patch.captured()||self.input.extra==Some(281)&&!self.retouch.painting.captured(){return self.patch_pointer(p,pos)}
        if let Some(t)=self.retouch.painting.queue.back().filter(|t|t.up.is_none()){
            let (first,start)=(t.first,t.origin);
            if p.id!=first.id||p.source!=first.source{
                if first.source==Source::Finger&&p.phase==Phase::Down{
                    self.cancel_last_track();
                    if p.source==Source::Finger{self.gesture(first,start);self.gesture(p,pos);return true}
                    return false
                }
                return true
            }
            if matches!(p.phase,Phase::Cancel|Phase::Leave){self.cancel_last_track();return true}
            if !matches!(p.phase,Phase::Move|Phase::Up){return true}
            let raw=self.point(p,pos);
            self.input.hover=Some(pos);
            let t=self.retouch.painting.queue.back_mut().unwrap();
            if p.phase==Phase::Up{t.up=Some(raw);self.input.last=None}
            else if t.count>=65536{self.cancel_last_track();self.message="修饰笔迹过长，请分段绘制".into()}
            else{t.points.push_back(raw);t.count+=1;self.input.last=Some(raw);}
            self.context.request_repaint();return true
        }
        let Some(kind)=self.input.extra.and_then(Kind::command)else{return false};
        if p.phase!=Phase::Down||!self.in_canvas(pos)||!self.view.hit(pos)||self.input.space
            ||self.input.contact.is_some()||self.input.turn_tool||self.input.pan_tool||self.input.zoom_tool
            ||self.input.picker||p.buttons&4!=0||p.source==Source::Finger&&!self.finger_paint{return false}
        if p.buttons&2!=0&&(p.source==Source::Mouse||p.source==Source::Pen&&self.controls.barrel==Barrel::Pick){return false}
        if self.retouch.modal()||self.selections.busy()||self.paths.busy(){return true}
        if self.paint.busy()||self.editor.drawing(){self.finish_ink()}
        self.ensure_retouch();
        self.input.hover=Some(pos);
        let raw=self.point(p,pos);
        if (kind==Kind::Clone||kind==Kind::Heal&&!self.retouch.healing.pattern)&&(self.raw.modifiers.alt||self.retouch.sources.pick){
            let mut sources=std::mem::take(&mut self.retouch.sources);
            let prior=(sources.range,sources.ignore);
            if kind==Kind::Heal{
                let o=self.retouch.healing.settings;sources.range=o.range;sources.ignore=o.ignore_adjust;
            }
            self.message=match sources.select(self,[raw.x as f64,raw.y as f64]){
                Ok(())=>format!("已设置仿制源 {}",sources.index+1),Err(e)=>e,
            };
            self.retouch.overlay=Default::default();
            (sources.range,sources.ignore)=prior;
            self.retouch.sources=sources;self.context.request_repaint();return true
        }
        if self.raw.modifiers.alt{return false}
        if let Err(e)=core::editable(self.editor.doc()){self.message=e;return true}
        if self.retouch.painting.queue.len()>=16{self.message="正在提交上一批修饰笔迹，请稍候".into();return true}
        match Track::prepare(self,kind,p,pos,raw){
            Err(e)=>self.message=e,
            Ok(track)=>{
                if self.retouch.painting.queue.is_empty(){self.retouch.painting.stamp=Some(Stamp::new(self));}
                self.retouch.painting.queue.push_back(track);
                self.input.last=Some(raw);self.message.clear();
                self.context.request_repaint();
            }
        }
        true
    }
}
