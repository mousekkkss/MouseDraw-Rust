use super::*;
use crate::gesture::Barrel;

pub(super) struct Drag{
    first:Pointer,screen:Pos2,revision:u64,base:Axis,offset:f64,original:Option<usize>,
    pub value:State,pub index:Option<usize>,pub at:Point,pub remove:bool,
}
pub(super) struct StrokeLock{
    source:Source,id:u64,control:Constraint,before:InkPoint,
}
fn move_to(mut raw:InkPoint,p:Point)->InkPoint{
    raw.x=p.x as f32;raw.y=p.y as f32;raw
}
pub(super) fn between(a:InkPoint,b:InkPoint,p:Point,t:f64)->InkPoint{
    let f=t as f32;
    let angle=(b.azimuth-a.azimuth+std::f32::consts::PI).rem_euclid(std::f32::consts::TAU)-std::f32::consts::PI;
    InkPoint{x:p.x as f32,y:p.y as f32,pressure:a.pressure+(b.pressure-a.pressure)*f,
        tilt_x:a.tilt_x+(b.tilt_x-a.tilt_x)*f,tilt_y:a.tilt_y+(b.tilt_y-a.tilt_y)*f,
        azimuth:a.azimuth+angle*f,time_us:a.time_us.saturating_add((b.time_us.saturating_sub(a.time_us)as f64*t).round()as u64)}
}
pub(super) fn scale_axis(v:&View,top:bool)->Axis{
    let direction=if top{vec2(1.,0.)}else{vec2(0.,1.)};
    let delta=v.document(v.rect.min+direction)-v.document(v.rect.min);
    if delta.x.abs()>=delta.y.abs(){Axis::X}else{Axis::Y}
}
impl Desk{
    pub(crate) fn creative_trajectory(&self)->Option<(Point,core::Track)>{
        let s=self.aids.stroke.as_ref()?;
        Some((s.control.start(),s.control.active()?))
    }
    pub fn guided_ink(&mut self,p:Pointer,pos:Pos2)->InkPoint{
        let raw=self.point(p,pos);
        let at=Point::new(raw.x as f64,raw.y as f64);
        if p.phase==Phase::Down{
            self.aids.stroke=None;
            let rule=if let Some(rule)=self.creative_space(){
                rule
            }else{
                if self.aids.state.rulers.items.is_empty()||!self.aids.same(self.editor.doc(),self.projects.current.key){return raw;}
                &self.aids.state.rulers
            };
            let Some(control)=rule.begin(at,pixel(&self.view),&self.aids.layer)else{return raw;};
            let before=move_to(raw,control.start());
            self.aids.stroke=Some(StrokeLock{source:p.source,id:p.id,control,before});
            return before;
        }
        let Some(mut lock)=self.aids.stroke.take()else{return raw;};
        if (p.source,p.id)!=(lock.source,lock.id)||!matches!(p.phase,Phase::Move|Phase::Up){return raw;}
        let last=lock.before;
        let q=lock.control.update(at,p.phase==Phase::Up,|xy,t|{
            let sample=between(last,raw,xy,t);
            self.ruler_intermediate(sample);
        });
        let next=move_to(raw,q);
        if p.phase==Phase::Move{lock.before=next;self.aids.stroke=Some(lock);}
        next
    }
    fn align_guide_result(&mut self,hit:Hit)->Pos2{
        let p=pos(hit.point);
        self.aids.align=if self.aids.prefs.smart&&hit.active(){
            self.context.request_repaint_after(std::time::Duration::from_millis(460));
            Some((hit,self.now+0.45))
        }else{None};
        p
    }
    pub fn snap_layout(&mut self,at:Pos2,origin:Option<Pos2>)->Pos2{
        if self.raw.modifiers.ctrl||!self.aids.prefs.snaps.active()||!self.aids.same(self.editor.doc(),self.projects.current.key){return at;}
        let mut opts=self.aids.prefs.snaps.clone();
        if !self.aids.prefs.show{opts.guides=false;}
        let hit=self.aids.targets.snap_point(point(at),origin.map(point),&self.aids.state.guides,&opts,pixel(&self.view));
        self.align_guide_result(hit)
    }
    pub fn snap_rect(&mut self,box_:Rect)->Vec2{
        self.snap_bounds(box_,false)
    }
    pub(crate) fn snap_bounds(&mut self,box_:Rect,moving_selection:bool)->Vec2{
        if self.raw.modifiers.ctrl||!self.aids.prefs.snaps.active()||!self.aids.same(self.editor.doc(),self.projects.current.key){return Vec2::ZERO;}
        let mut opts=self.aids.prefs.snaps.clone();
        if !self.aids.prefs.show{opts.guides=false;}
        if moving_selection{opts.selection=false;}
        let owner=if moving_selection{0}else{self.editor.doc().active};
        let hit=self.aids.targets.align(bounds(box_),owner,&self.aids.state.guides,&opts,pixel(&self.view));
        self.align_guide_result(hit)-box_.min
    }
    fn preview_guide(&mut self,drag:&mut Drag,at:Pos2){
        let v=&self.view;
        let q=point(v.document(at));
        drag.at=q;
        let modifiers=self.raw.modifiers;
        let b=&mut drag.value.guides;
        let grid=b.grid.clone().unwrap_or_default();
        let round=|n:f64,axis:Axis,origin:f64|{
            let step=grid.pitch(axis);
            if modifiers.shift{origin+((n-origin)/step).round()*step}else{n}
        };
        if let Some(i)=drag.index{
            let l=&mut b.items[i];
            l.axis=if modifiers.alt{drag.base.other()}else{drag.base};
            let normal=l.normal();
            l.at=round(normal.dot(q)-drag.offset,l.axis,normal.dot(b.origin));
            drag.remove=!self.view.rect.contains(at);
            if !modifiers.ctrl&&!modifiers.shift&&l.angle.abs()<1e-7{
                let mut opts=self.aids.prefs.snaps.clone();opts.guides=false;
                let aligned=self.aids.targets.snap_point(q,None,&self.aids.state.guides,&opts,pixel(v));
                l.at+=l.axis.coord(aligned.point-q);
                self.align_guide_result(aligned);
            }
        }else{
            b.origin=if modifiers.shift{Point::new(round(q.x,Axis::X,0.),round(q.y,Axis::Y,0.))}
                else if modifiers.ctrl{q}else{point(self.snap_layout(pos(q),None))};
        }
    }
    pub fn guides_pointer(&mut self,p:Pointer,position:Pos2)->bool{
        if self.creative_dragging()&&self.creative_pointer(p,position){return true;}
        if self.input.extra==Some(275)&&self.creative_active()&&self.clone_anchor_pointer(p,position){return true;}
        if let Some(mut drag)=self.aids.drag.take(){
            if (drag.first.id,drag.first.source)!=(p.id,p.source){
                if drag.first.source==Source::Finger&&p.phase==Phase::Down{
                    if p.source==Source::Finger{self.gesture(drag.first,drag.screen);self.gesture(p,position);return true;}
                    return false;
                }
                self.aids.drag=Some(drag);return true;
            }
            if matches!(p.phase,Phase::Cancel|Phase::Leave){self.aids.align=None;return true;}
            if !matches!(p.phase,Phase::Move|Phase::Up){self.aids.drag=Some(drag);return true;}
            self.preview_guide(&mut drag,position);
            if p.phase!=Phase::Up{self.aids.drag=Some(drag);return true;}
            self.aids.align=None;
            if self.editor.revision()!=drag.revision||!self.aids.same(self.editor.doc(),self.projects.current.key){
                self.message="工程已变化，未保存此次拖动".into();return true;
            }
            if let Some(i)=drag.index{
                if drag.remove{
                    if drag.original.is_none(){return true;}
                    drag.value.guides.items.remove(i);
                }
                self.aids.prefs.show=true;
            }else if (drag.screen-position).length()<3.{drag.value.guides.origin=Point::ZERO;}
            if let Err(e)=self.save_guides(drag.value,"拖动参考线"){self.message=e;}
            return true;
        }
        if p.phase!=Phase::Down||self.aids.modal()||self.aids.busy()||self.aids.pending.is_some()||
            self.geometry.active()||self.paths.editing()||self.paths.busy()||self.selections.painting()||self.selections.busy()||
            self.input.pan_tool||self.input.space||self.input.turn_tool||self.input.zoom_tool||self.input.contact.is_some()||
            p.buttons&4!=0||p.source==Source::Pen&&p.buttons&2!=0&&self.controls.barrel==Barrel::Pick{return false;}
        if self.creative_pointer(p,position){return true;}
        let view=self.view;let rect=view.rect;
        if !rect.is_positive(){return false;}
        let top=self.rulers&&position.y<rect.top()&&position.y>=rect.top()-20.&&position.x>=rect.left()-20.&&position.x<=rect.right();
        let left=self.rulers&&position.x<rect.left()&&position.x>=rect.left()-20.&&position.y>=rect.top()-20.&&position.y<=rect.bottom();
        let pick=self.input.extra==Some(264)||self.raw.modifiers.ctrl||self.raw.modifiers.command;
        if !(top||left||pick&&self.aids.prefs.show&&!self.aids.state.guides.items.is_empty()){return false;}
        if !self.in_canvas(rect.clamp(position))||self.context.layer_id_at(position).is_some_and(|l|l.order>egui::Order::Background){return false;}
        let q=point(view.document(position));
        let reach=if p.source==Source::Finger{13.}else{5.};
        let existing=if top||left{None}else{self.aids.state.guides.hit(q,reach*pixel(&view))};
        if !top&&!left&&existing.is_none(){return false;}
        if p.source==Source::Mouse&&p.buttons&2!=0{
            self.aids.open(if existing.is_some(){225}else{228},self.editor.doc(),self.shell.options.symmetry,self.grid,self.rulers);
            if let Some(i)=existing&&let Some(d)=self.aids.dialog.as_mut(){d.selected=i;}
            return true;
        }
        if self.aids.prefs.locked{self.message="参考线已锁定".into();return true;}
        let mut state=self.aids.state.clone();
        let base=existing.map_or_else(||scale_axis(&view,top).other(),|i|state.guides.items[i].axis);
        let index=if top&&left{None}
            else if existing.is_some(){existing}
            else{
                if state.guides.items.len()>=core::MAX_LINES{self.message="参考线已达到上限".into();return true;}
                let n=state.guides.items.len();
                let id=(1..=n+1).map(|j|format!("guide-{j}")).find(|id|state.guides.items.iter().all(|l|&l.id!=id)).unwrap();
                state.guides.items.push(Line{id,axis:base,at:base.coord(q),color:core::hex(self.aids.prefs.guide),..Default::default()});
                Some(n)
            };
        let offset=existing.map_or(0.,|i|state.guides.items[i].signed(q));
        self.aids.drag=Some(Drag{first:p,screen:position,base,index,revision:self.editor.revision(),offset,
            original:existing,value:state,at:q,remove:false});
        true
    }
}
