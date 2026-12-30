//! Raw stylus and touch packets arbitrate between scrolling, swiping and
//! reordering before egui's mouse compatibility events can turn them into taps.
use super::*;
use crate::{Pointer,Source,Phase};
use egui::{Pos2, Vec2};
use mousedraw_canvas::Placement;
use std::time::{Duration,Instant};

const DELAY:u64=345_000;
const SLOP:f32=8.;
const SWIPE:f32=29.;
#[derive(Clone,Copy)]
pub(super) struct Row{
    pub id:LayerId,
    pub body:Rect,
    pub thumb:Rect,
    pub eye:Rect,
    pub can_sort:bool,
}
#[derive(Clone,Copy,PartialEq,Debug)]
enum Intent {Pending,Sort,Scroll,Swipe}
#[derive(Clone,Copy)]
struct Track {
    owner:(Source,u64),
    project:u64,
    revision:u64,
    layer:LayerId,
    allow_sort:bool,
    start:Pos2,
    at:Pos2,
    intent:Intent,
    time:u64,
    received:Instant,
    highlighted:bool,
}
impl Track{
    fn current(&self,d:&Desk)->bool{
        self.project==d.projects.current.key && self.revision==d.editor.revision()
            && !d.focus && d.workbench_available(self.start)
    }
    // Use a clock local to this contact for the stationary highlight. The
    // previous frame may be arbitrarily old after an idle, on-demand redraw.
    // Only native sample times may turn a queued drag into a reorder.
    fn timer(&mut self)->Option<Duration>{
        if self.intent!=Intent::Pending || !self.allow_sort{return None;}
        let wait=Duration::from_micros(DELAY).saturating_sub(self.received.elapsed());
        self.highlighted=wait.is_zero();
        (!self.highlighted).then_some(wait)
    }
    fn moved(&self)->bool{
        (self.at-self.start).length_sq()>=SLOP*SLOP
    }
    fn edge(&self,r:Rect,offset:f32,max:f32)->f32{
        if self.intent!=Intent::Sort || !self.moved(){return 0.;}
        let step=if self.at.y<r.top()+32.{-6.}else if self.at.y>r.bottom()-32.{6.}else{0.};
        (offset+step).clamp(0.,max)-offset
    }
    fn update(&mut self,pos:Pos2,stamp:u64){
        if self.intent==Intent::Pending{
            let stride=pos-self.start;
            if self.allow_sort && stamp.saturating_sub(self.time)>=DELAY{
                self.intent=Intent::Sort;
            } else if stride.length_sq()>=SLOP*SLOP{
                self.intent=if stride.x.abs()>=stride.y.abs()*1.2{Intent::Swipe}else{Intent::Scroll};
            }
        }
        self.at=pos;
    }
}
#[derive(Default)]
pub(super) struct Gestures{
    frame:u64,
    strip:bool,
    panel:Option<(egui::LayerId,Rect)>,
    tracking:Option<Track>,
    pub rows:Vec<Row>,
    pub quick:Option<LayerId>,
    pub offset:f32,
    pub max_offset:f32,
    pub range:Option<(u64,LayerId,LayerId)>,
    pending_scroll:f32,
}
impl Gestures{
    fn row_at(&self,y:f32)->Option<Row>{
        let (_,clip)=self.panel?;
        if !clip.y_range().contains(y){return None;}
        self.rows.iter().find(|h|h.body.y_range().contains(y)).copied()
    }
    pub fn prepare(&mut self,d:&Desk,ui:&Ui,r:Rect,strip:bool)->Option<f32>{
        let panel=(ui.layer_id(),r.intersect(ui.clip_rect()));
        if self.strip!=strip || self.frame+1<d.frame_count
            || self.tracking.is_some_and(|t|self.panel!=Some(panel)||!t.current(d)){
            self.tracking=None;
            self.quick=None;
            self.pending_scroll=0.;
        }
        self.frame=d.frame_count;
        self.strip=strip;
        self.panel=Some(panel);
        self.rows.clear();
        if let Some(t)=&mut self.tracking{
            if let Some(wait)=t.timer(){ui.ctx().request_repaint_after(wait);}
            let step=t.edge(panel.1,self.offset,self.max_offset);
            if step.abs()>0.01{
                self.pending_scroll+=step;
                ui.ctx().request_repaint();
            }
        }
        let scroll=std::mem::take(&mut self.pending_scroll);
        (scroll.abs()>0.01).then_some((self.offset+scroll).max(0.))
    }
    pub fn shift(&self,id:LayerId)->Vec2{
        if let Some(t)=self.tracking && t.layer==id && t.intent==Intent::Swipe{
            return vec2(((t.at.x-t.start.x)*0.5).clamp(-36.,36.),0.);
        }
        Vec2::ZERO
    }
    pub fn highlight(&self,ui:&Ui,id:LayerId,r:Rect,c:Chrome){
        let Some(t)=self.tracking else{return;};
        if t.intent!=Intent::Sort && !(t.intent==Intent::Pending && t.highlighted){return;}
        if t.layer==id{
            ui.painter().rect_stroke(r.shrink(1.),6.,Stroke::new(2.,c.accent),StrokeKind::Inside);
        }else if r.y_range().contains(t.at.y)&&id!=PAPER{
            let y=if t.at.y<t.start.y{r.top()}else{r.bottom()};
            ui.painter().hline(r.x_range(),y,Stroke::new(3.,c.accent));
        }
    }
}
impl Desk{
    pub fn cancel_layer_drag(&mut self)->bool{
        let panel=&mut self.dock.layers;
        let dragging=panel.touch.tracking.take().is_some();
        panel.touch.pending_scroll=0.;
        panel.drag=None;
        panel.sweep=None;
        let quick=panel.touch.quick.take().is_some();
        panel.touch.range=None;
        dragging||quick
    }
    pub fn touch_layer_pointer(&mut self,p:Pointer,pos:Pos2)->bool{
        let mut track=self.dock.layers.touch.tracking;
        if track.is_none() {
            if p.phase!=Phase::Down || p.buttons&14!=0 || self.input.ui.is_some() || self.input.contact.is_some()
                || self.input.swatch.is_some()||self.input.gesture.active()||self.input.pan.is_some()||self.input.sampling.is_some()
                || self.shell.adjust.dragging()||self.focus||self.dock.layers.edit.is_some()
                || self.raw.modifiers!=egui::Modifiers::NONE{return false;}
            let state=&self.dock.layers.touch;
            let Some((layer,clip))=state.panel else{return false;};
            if state.frame!=self.frame_count || !clip.contains(pos)||self.context.layer_id_at(pos)!=Some(layer)
                || !self.workbench_available(pos){return false;}
            let Some(row)=state.row_at(pos.y)else{return false;};
            if !row.body.contains(pos)||row.eye.contains(pos)||row.id==PAPER{return false;}
            let thumb=row.thumb.contains(pos);
            if state.quick==Some(row.id)&&!thumb{return false;}
            if !thumb && (pos.x>=row.eye.left()-50. || self.editor.doc().layer(row.id).is_some_and(|l|
                l.mask.is_some()&&pos.x<row.thumb.right()+60.)){return false;}
            track=Some(Track{owner:(p.source,p.id),layer:row.id,allow_sort:thumb&&row.can_sort,
                project:self.projects.current.key,revision:self.editor.revision(),
                start:pos,at:pos,intent:Intent::Pending,time:p.time_us,
                received:Instant::now(),highlighted:false});
            self.input.hover=None;
            self.raw.events.push(egui::Event::PointerGone);
        }
        let Some(mut t)=track else{return false;};
        if t.owner!=(p.source,p.id){return true;}
        if matches!(p.phase,Phase::Cancel|Phase::Leave) || !t.current(self) {
            self.cancel_layer_drag();self.context.request_repaint();return true;
        }
        if p.phase==Phase::Hover{return true;}
        let before=t.at;
        t.update(pos,p.time_us);
        self.timing.control();
        self.context.request_repaint();
        let state=&mut self.dock.layers.touch;
        if t.intent==Intent::Scroll{state.pending_scroll+=before.y-pos.y;}
        state.tracking=(p.phase!=Phase::Up).then_some(t);
        if p.phase==Phase::Up{
            // A drag can outlive its panel or end under a newly opened popup.
            // Keep horizontal swipes valid outside a narrow thumbnail rail.
            let covered=state.frame!=self.frame_count || state.panel.is_none_or(|(layer,clip)|{
                self.context.layer_id_at(t.start)!=Some(layer)
                    || t.intent==Intent::Sort && (!clip.contains(pos)
                        || self.context.layer_id_at(pos)!=Some(layer))
            });
            if covered{
                self.cancel_layer_drag();
                return true;
            }
            let mut layers=std::mem::take(&mut self.dock.layers);
            layers.release_touch(self,t);
            self.dock.layers=layers;
        }
        true
    }
}
impl LayerPanel{
    fn release_touch(&mut self,d:&mut Desk,t:Track){
        let id=t.layer;
        let Some(layer)=d.editor.doc().layer(id) else{return;};
        let strip=self.touch.strip;
        let group=layer.group;
        let dx=t.at.x-t.start.x;
        match t.intent{
            Intent::Scroll=>{},
            Intent::Pending=>{
                if self.touch.quick.take().is_some(){return;}
                let Some(row)=self.touch.row_at(t.at.y) else{return;};
                if row.id!=id||!row.body.contains(t.at){return;}
                self.touch.range=None;
                if self.multi&&!strip{
                    self.toggle_member(d,id);
                    return;
                }
                let active=d.activate_panel_layer(id,true)==(id,false);
                self.selected.clear();
                d.editor.edit_mask(false);
                if group&&row.thumb.contains(t.start) {
                    edit(d,"折叠图层组",|doc|doc.active_mut().expanded=!doc.active_layer().expanded);
                }else if active{
                    if strip&&!d.creative_active(){d.panel=true;}
                    else{self.run(d,Action::Options);}
                }
            }
            Intent::Swipe=>{
                if dx.abs()<=SWIPE{return;}
                if strip{
                    if dx<0.{
                        d.activate_panel_layer(id,true);
                        self.run(d,Action::Options);
                    }else{self.options_open=false;}
                }else if dx<0.{
                    self.touch.quick=(self.touch.quick!=Some(id)).then_some(id);
                }else if self.touch.quick.take().is_none(){
                    self.touch.range=None;
                    self.multi=true;
                    self.toggle_member(d,id);
                }
            }
            Intent::Sort=>{
                if !t.moved(){return;}
                let Some(to)=self.touch.row_at(t.at.y)else{return;};
                if to.id==id||to.id==PAPER{return;}
                d.finish_ink();
                if let Err(e)=d.editor.place_layer(id,to.id,Placement::SwapPosition){d.message=e;}
                else{self.selected.clear();self.touch.quick=None;}
            }
        }
    }
    pub(super) fn quick_strip(&mut self,ui:&Ui,d:&mut Desk,id:LayerId,r:Rect,c:Chrome){
        let Some(layer)=d.editor.doc().layer(id)else{return;};
        let locked=layer.locked;
        let clear=!locked&&!layer.lock_pixels&&!layer.alpha_lock&&!layer.group;
        let remove=!locked&&d.editor.doc().layers.len()>1;
        let left=r.left()+62.;
        let w=((r.right()-left-5.)/5.).max(1.);
        let mut action=None;
        for (i,(icon,label,operation,ok)) in [
            (Icon::Lock,if locked{"解锁"}else{"锁定"},Some(Action::Lock),true),
            (Icon::Copy,"复制",Some(Action::Duplicate),true),
            (Icon::BrushCleaning,"清除",Some(Action::Clear),clear),
            (Icon::Trash2,"删除",Some(Action::Remove),remove),
            (Icon::X,"收起",None,true),
        ].into_iter().enumerate(){
            let b=cell(left+i as f32*w,r.top()+6.,w,r.height()-12.);
            let hit=ui.interact(b,ui.id().with(("quick",id,i)),if ok{Sense::click()}else{Sense::hover()});
            let fg=if !ok{c.grip}else if i==3{c.accent}else{c.text};
            if ok&&hit.hovered(){ui.painter().rect_filled(b.shrink(2.),7.,c.hover);}
            glyph(ui,b.translate(vec2(0.,if w>35.{-9.}else{0.})),icon,16.,fg);
            if w>35.{center(ui,b.translate(vec2(0.,12.)),label,11.5,fg);}
            if hit.on_hover_text(label).clicked()&&ok{self.touch.quick=None;action=operation;}
        }
        if let Some(action)=action{
            d.activate_panel_layer(id,true);d.editor.edit_mask(false);
            self.selected.clear();self.multi=false;
            self.run(d,action);
        }
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    use crate::{Event,shell::Mode};
    fn desk(strip:bool)->Desk{
        let mut d=Desk::new(Default::default(),true,None);
        d.size=[2560,1600];d.ppp=2.;
        d.choose_layout(if strip{Mode::Sketch}else{Mode::Tablet});
        d.panel=!strip;
        for _ in 0..3{d.editor.add_layer().unwrap();}
        for i in 1..=5{let _=d.run(Duration::from_millis(i*16));}
        assert!(d.dock.layers.touch.rows.len()>=4);
        d
    }
    fn row(d:&Desk,index:usize)->Row{d.dock.layers.touch.rows[index]}
    fn at(d:&mut Desk,p:Pos2,phase:Phase,time_us:u64){
        d.event(Event::Pointer(Pointer{id:7,source:Source::Finger,phase,
            x:p.x*d.ppp,y:p.y*d.ppp,pressure:1.,tilt_x:0.,tilt_y:0.,azimuth:0.,buttons:1,time_us}));
    }
    fn order(d:&Desk)->Vec<u64>{d.editor.doc().layers.iter().map(|l|l.id).collect()}
    fn modified_click(d:&mut Desk,point:Pos2,ctrl:bool,shift:bool,alt:bool){
        d.event(Event::Modifiers(egui::Modifiers{ctrl,command:ctrl,shift,alt,..Default::default()}));
        for (phase,add) in [(Phase::Down,0),(Phase::Up,15_000)]{
            d.event(Event::Pointer(Pointer{id:8,source:Source::Mouse,phase,
                x:point.x*d.ppp,y:point.y*d.ppp,pressure:1.,tilt_x:0.,tilt_y:0.,azimuth:0.,
                buttons:1,time_us:(d.now*1e6) as u64+add}));
        }
        // The key is already up by the time the renderer draws the panel.
        d.event(Event::Modifiers(egui::Modifiers::NONE));
        let _=d.run(Duration::from_secs_f64(d.now+0.08));
        let start=Instant::now();
        while d.selections.busy(){
            d.tick_selection();
            assert!(start.elapsed()<Duration::from_secs(10),"{}",d.message);
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    #[test]
    fn modified_row_click_loads_exact_layer_or_mask_alpha_without_retargeting_the_brush(){
        let mut d=desk(false);
        let active=d.editor.doc().active;
        let source=row(&d,1);
        let second=row(&d,2);
        d.editor.edit("合成图层与蒙版",|doc|{
            let width=doc.width;
            let a=doc.layers.iter_mut().find(|l|l.id==source.id).unwrap();
            a.pixels.row_mut(20,22,width)[0]=[65535;4];
            a.pixels.row_mut(21,22,width)[0]=[0,0,0,21845];
            a.mask_default=0;
            let mut mask=mousedraw_canvas::Tiles::default();
            mask.row_mut(24,22,width)[0]=[0,0,0,30011];
            a.mask=Some(mask);
            let b=doc.layers.iter_mut().find(|l|l.id==second.id).unwrap();
            b.pixels.row_mut(22,22,width)[0]=[65535;4];
            Ok(())
        }).unwrap();
        let _=d.run(Duration::from_millis(140));
        let label=source.body.right_center()-vec2(64.,0.);
        let b=second.thumb.center();
        let read=|d:&Desk|{
            let m=d.editor.doc().selection.as_ref().unwrap();
            [20,21,22,24].map(|x|m.value(x,22))
        };
        modified_click(&mut d,label,true,false,true);
        assert!(d.editor.doc().selection.is_none());
        modified_click(&mut d,label,true,false,false);
        assert_eq!(read(&d),[65535,21845,0,0]);
        modified_click(&mut d,b,true,true,false);
        assert_eq!(read(&d),[65535,21845,65535,0]);
        modified_click(&mut d,b,true,false,true);
        assert_eq!(read(&d),[65535,21845,0,0]);
        modified_click(&mut d,b,true,true,true);
        assert!(d.editor.doc().selection.as_ref().is_none_or(|s|s.bounds().is_none()));
        modified_click(&mut d,source.thumb.center()+vec2(55.,0.),true,false,false);
        assert_eq!(read(&d),[0,0,0,30011]);
        assert_eq!(d.editor.doc().active,active);
        assert!(!d.editor.doc().edit_mask && !d.dock.layers.options_open);
    }
    #[test]
    fn modified_ranges_shrink_from_the_original_anchor_and_alt_removes_the_active_row(){
        let mut d=desk(false);
        let anchor=row(&d,0);
        let near=row(&d,1);
        let far=row(&d,3);
        assert_eq!(d.editor.doc().active,anchor.id);
        modified_click(&mut d,far.thumb.center(),false,true,false);
        assert_eq!(d.dock.layers.selected.len(),4);
        modified_click(&mut d,near.thumb.center(),false,true,false);
        assert_eq!(d.editor.doc().active,near.id);
        assert_eq!(d.dock.layers.selected.len(),2);
        assert!(d.dock.layers.selected.contains(&anchor.id));
        modified_click(&mut d,near.thumb.center(),false,false,true);
        assert_eq!(d.dock.layers.selected_layers(d.editor.doc()),[anchor.id]);
    }
    #[test]
    fn unchecking_the_active_swiped_layer_excludes_it_from_batch_actions(){
        let mut d=desk(false);
        let anchor=d.editor.doc().active;
        let other=row(&d,1);
        let pos=other.thumb.center();
        at(&mut d,pos,Phase::Down,1_000_000);
        at(&mut d,pos+vec2(55.,0.),Phase::Up,1_030_000);
        assert!(d.dock.layers.multi);
        assert_eq!(d.editor.doc().active,other.id);
        at(&mut d,pos,Phase::Down,1_160_000);
        at(&mut d,pos,Phase::Up,1_210_000);
        assert_eq!(d.editor.doc().active,anchor);
        assert_eq!(d.dock.layers.selected_layers(d.editor.doc()),[anchor]);
        let before=order(&d);
        let mut panel=std::mem::take(&mut d.dock.layers);
        panel.run(&mut d,Action::Duplicate);
        assert_eq!(order(&d).len(),before.len()+1);
        assert!(d.editor.undo());
        assert_eq!(order(&d),before);
    }
    #[test]
    fn after_idle_short_taps_still_select_then_open_the_layer(){
        for strip in [false,true]{
            let mut d=desk(strip);
            let before=order(&d);
            let target=row(&d,2);
            let start=target.thumb.center();
            at(&mut d,start,Phase::Down,9_000_000);
            // Last frame before Down was at 80 ms. The idle interval does
            // not count towards the pressed duration.
            let _=d.run(Duration::from_millis(9016));
            assert_eq!(d.dock.layers.touch.tracking.unwrap().intent,Intent::Pending);
            at(&mut d,start,Phase::Up,9_090_000);
            assert_eq!(d.editor.doc().active,target.id);
            assert_eq!(order(&d),before);
            at(&mut d,start,Phase::Down,10_000_000);
            let _=d.run(Duration::from_millis(10016));
            at(&mut d,start,Phase::Up,10_060_000);
            if strip{assert!(d.panel);}else{assert!(d.dock.layers.options_open);}
        }
    }
    #[test]
    fn delayed_native_scroll_cannot_reorder_after_the_hold_indicator_lights(){
        for strip in [false,true]{
            let mut d=desk(strip);
            for _ in 0..18{d.editor.add_layer().unwrap();}
            let _=d.run(Duration::from_millis(110));
            assert!(d.dock.layers.touch.max_offset>0.);
            let start=row(&d,4).thumb.center();
            let end=row(&d,1).thumb.center();
            let before=order(&d);
            at(&mut d,start,Phase::Down,2_000_000);
            d.dock.layers.touch.tracking.as_mut().unwrap().received-=Duration::from_secs(1);
            let _=d.run(Duration::from_secs(3));
            assert!(d.dock.layers.touch.tracking.unwrap().highlighted);
            at(&mut d,end,Phase::Move,2_018_000);
            assert_eq!(d.dock.layers.touch.tracking.unwrap().intent,Intent::Scroll);
            at(&mut d,end,Phase::Up,2_400_000);
            let _=d.run(Duration::from_millis(3020));
            assert!(d.dock.layers.touch.offset>0.);
            assert_eq!(order(&d),before);
        }
    }
    #[test]
    fn sort_stops_at_scroll_limits_and_requires_a_visible_drop(){
        for strip in [false,true]{
            let mut d=desk(strip);
            let before=order(&d);
            let start=row(&d,1).thumb.center();
            let end=row(&d,3).thumb.center();
            let (_,clip)=d.dock.layers.touch.panel.unwrap();
            at(&mut d,start,Phase::Down,10);
            let mut t=d.dock.layers.touch.tracking.unwrap();
            t.update(egui::pos2(start.x,clip.top()+1.),DELAY+10);
            assert_eq!(t.edge(clip,3.,400.),-3.);
            assert_eq!(t.edge(clip,0.,400.),0.);
            t.update(egui::pos2(start.x,clip.bottom()-1.),DELAY+20);
            assert_eq!(t.edge(clip,397.,400.),3.);
            assert_eq!(t.edge(clip,400.,400.),0.);
            at(&mut d,end,Phase::Move,DELAY+30);
            d.shell.settings=true;
            at(&mut d,end,Phase::Up,DELAY+40);
            d.shell.settings=false;
            assert!(d.dock.layers.touch.tracking.is_none());
            assert_eq!(order(&d),before);
            at(&mut d,start,Phase::Down,1_000_000);
            at(&mut d,end,Phase::Move,1_000_000+DELAY);
            at(&mut d,egui::pos2(clip.left()-15.,end.y),Phase::Up,1_400_000);
            assert_eq!(order(&d),before);
        }
    }
    #[test]
    fn long_thumbnail_drag_reorders_inside_a_single_history_step(){
        for strip in [false,true]{
            let mut d=desk(strip);
            let before=order(&d);
            let top=row(&d,0);
            let slot=row(&d,2);
            let start=top.thumb.center();
            let end=slot.thumb.center();
            for (delay,finish) in [(DELAY-1,Phase::Up),(DELAY,Phase::Cancel),(DELAY,Phase::Up)]{
                at(&mut d,start,Phase::Down,100);
                assert!(d.dock.layers.touch.tracking.is_some());
                at(&mut d,end,Phase::Move,100+delay);
                assert_eq!(order(&d),before);
                at(&mut d,end,finish,130+delay);
                assert!(d.input.contact.is_none()&&d.input.ui.is_none());
                if delay<DELAY||finish==Phase::Cancel{assert_eq!(order(&d),before);}
            }
            assert_eq!(order(&d)[1],top.id);
            assert!(d.editor.undo());assert_eq!(order(&d),before);
        }
    }
    #[test]
    fn swipes_have_an_exclusive_threshold_and_never_commit_pixels(){
        let mut d=desk(false);
        let tile=row(&d,1);
        let pt=tile.thumb.center();
        let rev=d.editor.revision();
        for (dx,want) in [(-29.,false),(-30.,true),(32.,false),(32.,false)]{
            at(&mut d,pt,Phase::Down,1_000_000);
            let end=pt+vec2(dx,0.);
            at(&mut d,end,Phase::Move,1_015_000);
            at(&mut d,end,Phase::Up,1_040_000);
            assert_eq!(d.dock.layers.touch.quick==Some(tile.id),want);
        }
        assert!(d.dock.layers.multi&&d.dock.layers.selected.contains(&tile.id));
        assert_eq!(d.editor.revision(),rev);
        at(&mut d,pt,Phase::Down,2_000_000);
        d.event(Event::Focus(false));
        assert!(d.dock.layers.touch.tracking.is_none());
    }
}
