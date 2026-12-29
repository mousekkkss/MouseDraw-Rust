use super::*;
use crate::gesture::Barrel;

pub(super) struct Drag{
    first:Pointer,screen:Pos2,at:Point,anchor:Point,change:Change,new:bool,removal:bool,revision:u64,
    pub book:Book,pub focus:Focus,pub discard:bool,pub current:Point,
}
#[derive(Clone,Copy)]
enum Change{Line(Line,Handle),Note(usize),Count(usize),Spot(usize)}
fn contains(p:Point,size:Vec2)->bool{p.x>=0.&&p.y>=0.&&p.x<size.x as f64&&p.y<size.y as f64}
fn centered(p:Point)->Point{Point::new(p.x.floor()+0.5,p.y.floor()+0.5)}
fn closest(it:impl Iterator<Item=Point>,p:Point,r:f64)->Option<usize>{
    it.enumerate().filter_map(|(i,v)|{
        let q=v-p;
        if q.x.abs()>r||q.y.abs()>r{return None;}
        let d=q.dot(q);(d<=r*r).then_some((i,d))
    }).min_by(|a,b|a.1.total_cmp(&b.1)).map(|v|v.0)
}
fn locked(origin:Point,target:Point)->Point{Line{a:origin,b:target,c:None}.drag(Handle::End,origin,target,true).b}
impl Drag{
    fn begin(d:&mut Desk,first:Pointer,screen:Pos2,code:u16)->Result<Option<Self>,String>{
        let at=point(d.view.document(screen));
        let radius=if first.source==Device::Finger{16.}else{8.}/d.view.zoom as f64;
        let m=&mut d.measures;
        let mut book=m.book.clone();let mut focus=m.focus;
        let mods=d.raw.modifiers;
        let removal=code!=244&&(mods.alt||m.remove||first.source==Device::Eraser||first.buttons&8!=0);
        let mut new=false;
        let mut anchor=at;
        let change=match code{
            244=>{
                let old=book.line;
                let hit=old.and_then(|line|line.hit(at,radius));
                let double=hit==Some(Handle::Body)&&m.last.is_some_and(|(q,t)|first.time_us.saturating_sub(t)<420000&&(at-q).norm()<radius*0.65);
                m.last=Some((at,first.time_us));
                let base=if let Some(mut l)=old&&(m.add_leg||double||mods.alt&&hit.is_some()){
                    if hit==Some(Handle::End)||hit==Some(Handle::Body)&&(l.b-at).norm()<(l.a-at).norm(){std::mem::swap(&mut l.a,&mut l.b);}
                    l.c=None;(l,Handle::Second)
                }else if let Some((line,part))=old.zip(hit){
                    (line,part)
                }else{
                    new=true;(Line{a:at,b:at,c:None},Handle::End)
                };
                book.show.ruler=true;
                Change::Line(base.0,base.1)
            }
            245=>{
                let index=if book.show.notes{closest(book.notes.iter().map(|v|v.at),at,radius*1.5)}else{None};
                let i=if let Some(i)=index{anchor=book.notes[i].at;i}else{
                    if removal{return Ok(None);}
                    new=true;book.add_note(at,m.prefs.author.clone(),m.prefs.note_color)?
                };
                focus.note=Some(i);book.show.notes=true;Change::Note(i)
            }
            246=>{
                let active=book.active_index();
                let hit=if !mods.shift&&book.show.counts{
                    std::iter::once(active).chain((0..book.groups.len()).filter(|&i|i!=active)).find_map(|i|{
                        let g=&book.groups[i];
                        if !g.visible{return None;}
                        closest(g.points.iter().copied(),at,radius+g.size as f64/d.view.zoom as f64).map(|k|(i,k))
                    })
                }else{None};
                let i=if let Some((group,i))=hit{
                    book.active=book.groups[group].id.clone();anchor=book.groups[group].points[i];i
                }else{
                    if removal{return Ok(None);}
                    if book.count()>=measure::MAX_POINTS{return Err("计数点已达到 40000 个".into());}
                    new=true;let points=Arc::make_mut(&mut book.group_mut().points);
                    points.push(at);points.len()-1
                };
                book.group_mut().visible=true;book.show.counts=true;focus.count=Some(i);Change::Count(i)
            }
            _=>{
                let existing=if book.show.samples{closest(book.samples.iter().map(|p|p.at),at,radius)}else{None};
                let i=if let Some(i)=existing{anchor=book.samples[i].at;i}else{
                    if removal{return Ok(None);}
                    if book.samples.len()+book.hidden_samples.len()>=measure::MAX_SPOTS{return Err("最多可设置 10 个取样点，包含画布外暂存点".into());}
                    let side=d.shell.options.sample_side;
                    book.samples.push(Spot{at:centered(at),size:if measure::SIZES.contains(&side){side}else{1}});
                    new=true;book.samples.len()-1
                };
                book.show.samples=true;focus.spot=Some(i);Change::Spot(i)
            }
        };
        Ok(Some(Self{first,screen,at,anchor,change,new,removal,revision:d.editor.revision(),book,focus,discard:removal,current:at}))
    }
    fn update(&mut self,d:&Desk,position:Pos2){
        let at=point(d.view.document(position));
        let shift=d.raw.modifiers.shift;
        let mut target=self.anchor+(at-self.at);
        if shift&&!self.new{target=locked(self.anchor,target);}
        self.current=target;
        self.discard=self.removal||!contains(target,d.view.size);
        match self.change{
            Change::Line(line,part)=>{
                self.discard=false;
                let q=if shift&&part==Handle::Body{locked(self.at,at)}else{at};
                self.book.line=Some(line.drag(part,self.at,q,shift));
            }
            Change::Spot(i)=>self.book.samples[i].at=centered(target),
            Change::Count(i)=>Arc::make_mut(&mut self.book.group_mut().points)[i]=target,
            Change::Note(i)=>self.book.notes[i].at=target,
        }
    }
    fn finish(mut self,d:&mut Desk){
        if d.editor.revision()!=self.revision||d.paint.busy()||d.editor.drawing(){
            d.message="原工程已变化，未应用此次测量".into();return;
        }
        if self.new&&self.discard{return;}
        let label=match self.change{
            Change::Line(_,_)=>{
                if !self.book.line.is_some_and(Line::valid)||(self.current-self.at).norm()*(d.view.zoom as f64)<0.8{return;}
                d.measures.add_leg=false;"调整测量线"
            }
            Change::Count(i)=>{
                if self.discard{Arc::make_mut(&mut self.book.group_mut().points).remove(i);self.focus.count=None;"删除计数标记"}
                else if self.new{"计数"}else{"移动计数标记"}
            }
            Change::Note(i)=>{
                if self.discard{self.book.notes.remove(i);self.focus.note=None;"删除注释"}
                else if self.new||(self.at-self.current).norm()*(d.view.zoom as f64)<3.{
                    d.open_measure(Tab::Notes,self.book,self.focus);return;
                }else{"移动注释"}
            }
            Change::Spot(i)=>{
                if self.discard{self.book.samples.remove(i);self.focus.spot=None;"移除取样点"}
                else if self.new{"添加颜色取样点"}else{"移动颜色取样点"}
            }
        };
        d.save_measure(self.book,label,self.focus);
    }
}
impl Desk{
    pub fn measure_pointer(&mut self,p:Pointer,at:Pos2)->bool{
        if let Some(mut drag)=self.measures.drag.take(){
            if (p.id,p.source)!=(drag.first.id,drag.first.source){
                if drag.first.source==Device::Finger&&p.phase==Phase::Down{
                    if p.source==Device::Finger{self.gesture(drag.first,drag.screen);self.gesture(p,at);return true;}
                    return false;
                }
                self.measures.drag=Some(drag);return true;
            }
            if matches!(p.phase,Phase::Cancel|Phase::Leave){return true;}
            if matches!(p.phase,Phase::Move|Phase::Up){drag.update(self,at);}
            if p.phase==Phase::Up{drag.finish(self);}else{self.measures.drag=Some(drag);}
            return true;
        }
        let Some(code)=self.current_measure()else{return false;};
        if code==261&&!self.raw.modifiers.shift{return false;}
        if p.phase!=Phase::Down||self.input.space||self.input.contact.is_some()||!self.in_canvas(at)||!self.view.hit(at)
            ||p.buttons&4!=0||p.source==Device::Finger&&!self.finger_paint
            ||p.source==Device::Pen&&p.buttons&2!=0&&self.controls.barrel==Barrel::Pick{return false;}
        if self.paint.busy()||self.editor.drawing(){self.finish_ink();}
        self.sync_measure();
        if !self.measure_ready(){return true;}
        if p.source==Device::Mouse&&p.buttons&2!=0{
            self.open_measure(Tab::from(code),self.measures.book.clone(),self.measures.focus);return true;
        }
        match Drag::begin(self,p,at,code){
            Ok(Some(mut drag))=>{drag.update(self,at);self.measures.drag=Some(drag);self.message.clear();}
            Ok(None)=>{}
            Err(e)=>self.message=e,
        }
        true
    }
    pub(super) fn edit_mark(&mut self,code:u16,delta:Option<Point>)->bool{
        if self.measures.busy()||self.measures.modal()||self.measure_captured(){return false;}
        let mut book=self.measures.book.clone();let mut focus=self.measures.focus;
        let target=|p:Point|delta.map(|q|p+q).filter(|q|contains(*q,self.view.size));
        match code{
            244 if book.line.is_some()=>{
                book.line=delta.map(|q|book.line.unwrap().map(|p|p+q));self.measures.add_leg=false;
            }
            245 if focus.note.is_some()=>{
                let i=focus.note.unwrap();
                if let Some(q)=target(book.notes[i].at){book.notes[i].at=q;}else if delta.is_none(){book.notes.remove(i);focus.note=None;}
            }
            246 if focus.count.is_some()=>{
                let i=focus.count.unwrap();
                let points=Arc::make_mut(&mut book.group_mut().points);
                if let Some(q)=target(points[i]){points[i]=q;}else if delta.is_none(){points.remove(i);focus.count=None;}
            }
            243|261 if focus.spot.is_some()=>{
                let i=focus.spot.unwrap();
                if let Some(q)=target(book.samples[i].at){book.samples[i].at=q;}else if delta.is_none(){book.samples.remove(i);focus.spot=None;}
            }
            _=>return false,
        }
        self.save_measure(book,if delta.is_some(){"微调测量标记"}else{"移除测量标记"},focus);
        true
    }
    pub fn measure_key(&mut self,key:Key,m:Modifiers)->bool{
        let Some(code)=self.current_measure()else{return false;};
        if self.measures.modal()||self.measures.busy()||self.measure_captured()||self.context.wants_keyboard_input()||
            m.alt||m.ctrl||m.command||m.mac_cmd{return false;}
        self.sync_measure();if !self.measure_ready(){return false;}
        let amount=if m.shift{10.}else{1.};
        let delta=match key{
            Key::Delete|Key::Backspace=>return self.edit_mark(code,None),
            Key::Escape=>return self.measure_cancel(),
            Key::Enter=>return self.measure_command(match code{244|246=>248,245=>253,_=>254}),
            Key::ArrowDown=>Point::new(0.,amount),Key::ArrowUp=>Point::new(0.,-amount),
            Key::ArrowRight=>Point::new(amount,0.),Key::ArrowLeft=>Point::new(-amount,0.),
            _=>return false,
        };
        self.edit_mark(code,Some(delta))
    }
}
