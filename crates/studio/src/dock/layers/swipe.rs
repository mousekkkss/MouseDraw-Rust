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
const DOUBLE:Duration=Duration::from_millis(275);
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
pub(super) enum EditorKind {Smart,Text,Gradient,Adjustment,Vector}
impl EditorKind {
    pub(super) fn of(layer:&mousedraw_canvas::Layer)->Option<Self>{
        use mousedraw_canvas::effect;
        if mousedraw_smart::is_smart(layer){Some(Self::Smart)}
        else if crate::typography::is_text(layer){Some(Self::Text)}
        else if effect::gradient(layer){Some(Self::Gradient)}
        else if effect::adjustment(layer){Some(Self::Adjustment)}
        else if effect::vector(layer){Some(Self::Vector)}
        else{None}
    }
    pub(super) fn open(self,d:&mut Desk,id:LayerId){
        match self{
            Self::Smart=>d.delivery("smartEdit"),
            Self::Text=>d.edit_text(id),
            Self::Gradient=>{d.gradient_command(0);}
            Self::Adjustment=>{d.edit_adjustment();}
            Self::Vector=>d.edit_path_layer(id),
        }
    }
}
#[derive(Clone,Copy)]
struct FirstTap {
    track:Track,
    released:u64,
    when:Instant,
    options:bool,
}
impl FirstTap {
    fn matches(self,d:&Desk,id:LayerId,p:Pointer,pos:Pos2)->bool{
        let radius=if p.source==Source::Finger{22.}else{12.};
        self.track.layer==id && self.track.owner.0==p.source
            && d.editor.doc().active==id && !d.editor.doc().edit_mask
            && p.time_us.checked_sub(self.released).is_some_and(|us|Duration::from_micros(us)<DOUBLE)
            && self.track.at.distance_sq(pos)<=radius*radius && self.track.current(d)
    }
}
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
    second:bool,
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
#[derive(Clone,Copy,PartialEq)]
struct Reveal {
    project:u64,
    active:LayerId,
    rows:usize,
    strip:bool,
    named:bool,
    row_height:f32,
    available:f32,
}

#[derive(Default)]
pub(super) struct Gestures{
    frame:u64,
    strip:bool,
    panel:Option<(egui::LayerId,Rect)>,
    tracking:Option<Track>,
    waiting:Option<FirstTap>,
    pub rows:Vec<Row>,
    pub quick:Option<LayerId>,
    pub offset:f32,
    pub max_offset:f32,
    pub range:Option<(u64,LayerId,LayerId)>,
    pending_scroll:f32,
    revealed:Option<Reveal>,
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
            self.waiting=None;
            self.quick=None;
            self.revealed=None;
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
    // Reveal a newly activated or inserted layer once. Never pull the
    // viewport back while the user is scrolling or reordering other rows.
    pub fn reveal(&mut self,d:&Desk,rows:&[LayerId],height:f32,gap:f32,available:f32)->Option<f32>{
        if self.tracking.is_some(){return None;}
        let sketch=self.strip && d.shell.active_layout==crate::shell::Mode::Sketch && !d.creative_active();
        if !sketch && !d.pad_strip_available(){return None;}
        let id=d.editor.doc().active;
        // The dock temporarily owns the panel, so use this frame's actual
        // viewport instead of reading a placeholder panel from Desk.
        let target=Reveal {
            project:d.projects.current.key,active:id,rows:rows.len(),strip:self.strip,
            named:sketch && self.panel.is_some_and(|(_,area)|area.width()>130.),
            row_height:height+gap,available,
        };
        if self.revealed==Some(target){return None;}
        self.revealed=Some(target);
        let top=rows.iter().position(|&key|key==id)? as f32*target.row_height;
        let bottom=top+height;
        let lo=(bottom-available).max(0.).min(top);
        Some(self.offset.clamp(lo,top))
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
    pub(crate) fn cancel_invalid_layer_release(&mut self,p:Pointer){
        let owner=(p.source,p.id);
        let layers=&self.dock.layers;
        if layers.touch.tracking.is_some_and(|t|t.owner==owner) || layers.sketch.add_owner()==Some(owner) {
            self.cancel_layer_drag();
            self.context.request_repaint();
        }
    }

    pub fn cancel_layer_drag(&mut self)->bool{
        let close_names=self.sketch_names_visible()&&!self.shell.tray.open()&&!self.brush_open&&!self.shell.palette
            && self.workbench_available(self.context.screen_rect().center());
        let panel=&mut self.dock.layers;
        let dragging=panel.touch.tracking.take().is_some();
        panel.touch.pending_scroll=0.;
        panel.drag=None;
        panel.sweep=None;
        let quick=panel.touch.quick.take().is_some();
        panel.touch.range=None;
        let waiting=panel.touch.waiting.take().is_some();
        let sketch=panel.cancel_sketch_controls();
        dragging||quick||waiting||sketch||close_names&&panel.sketch.collapse()
    }
    pub fn touch_layer_pointer(&mut self,p:Pointer,pos:Pos2)->bool{
        if self.dock.layers.touch.tracking.is_none() && self.sketch_layer_pointer(p,pos){return true;}
        let previous=if p.phase==Phase::Down{self.dock.layers.touch.waiting.take()}else{None};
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
            let named=state.strip &&self.sketch_names_visible();
            if !named && !thumb && (pos.x>=row.eye.left()-50. || self.editor.doc().layer(row.id).is_some_and(|l|
                l.mask.is_some()&&pos.x<row.thumb.right()+60.)){return false;}
            track=Some(Track{owner:(p.source,p.id),layer:row.id,allow_sort:(thumb||named)&&row.can_sort,
                project:self.projects.current.key,revision:self.editor.revision(),
                start:pos,at:pos,intent:Intent::Pending,time:p.time_us,
                received:Instant::now(),highlighted:false,
                second:thumb && previous.is_some_and(|first|first.matches(self,row.id,p,pos))});
            self.input.hover=None;
            self.raw.events.push(egui::Event::PointerGone);
        }
        let Some(mut t)=track else{return false;};
        if t.owner!=(p.source,p.id){
            if p.phase==Phase::Down && t.second{self.cancel_layer_drag();}
            return true;
        }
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
            layers.release_touch(self,t,p.time_us);
            self.dock.layers=layers;
        }
        true
    }
}
impl LayerPanel{
    // Keep only editable thumbnails on screen for a second tap. Neither a
    // flexing layout nor a slow scroll may turn a stale tap into a dialog.
    pub(super) fn finish_thumbnail(&mut self,d:&Desk,ui:&Ui){
        let Some(first)=self.touch.waiting else{return;};
        let t=first.track;
        let visible=self.touch.panel.is_some_and(|(layer,clip)|
            clip.contains(t.at) && ui.ctx().layer_id_at(t.at)==Some(layer))
            && self.touch.row_at(t.at.y).is_some_and(|r|r.id==t.layer && r.thumb.contains(t.at));
        if self.touch.strip || !visible || self.multi || self.options_open || self.edit.is_some()
            || d.editor.doc().active!=t.layer || d.editor.doc().edit_mask || !t.current(d)
            || d.input.contact.is_some() || d.input.ui.is_some() || d.input.gesture.active()
            || ui.input(|i|i.raw_scroll_delta!=Vec2::ZERO || i.pointer.any_down())
        {
            self.touch.waiting=None;
            return;
        }
        let remaining=DOUBLE.saturating_sub(first.when.elapsed());
        if !remaining.is_zero(){
            ui.ctx().request_repaint_after(remaining);
        }else{
            self.touch.waiting=None;
            if first.options{
                self.options_open=true;
                ui.ctx().request_repaint();
            }
        }
    }
    fn release_touch(&mut self,d:&mut Desk,t:Track,released:u64){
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
                let editor=if !strip && !group && row.thumb.contains(t.start) && row.thumb.contains(t.at){
                    EditorKind::of(layer)
                }else{None};
                let active=d.activate_panel_layer(id,true)==(id,false);
                self.selected.clear();
                d.editor.edit_mask(false);
                if group&&row.thumb.contains(t.start) {
                    edit(d,"折叠图层组",|doc|doc.active_mut().expanded=!doc.active_layer().expanded);
                }else if let Some(kind)=editor{
                    if t.second && active{
                        kind.open(d,id);
                    }else{
                        self.touch.waiting=Some(FirstTap{track:t,released,when:Instant::now(),options:active});
                    }
                }else if active{
                    if strip&&d.pad_strip_available(){
                        d.shell.options.pad_layer_strip=false;
                        self.run(d,Action::Options);
                    }else if strip&&!d.creative_active(){self.toggle_sketch_card(d,false);}
                    else{self.run(d,Action::Options);}
                }
            }
            Intent::Swipe=>{
                if dx.abs()<=SWIPE{return;}
                if strip && d.pad_strip_available(){
                    d.shell.options.pad_layer_strip=false;
                    d.context.request_repaint();
                }else if strip{
                    if dx<0.{
                        d.activate_panel_layer(id,true);
                        if d.creative_active(){
                            self.run(d,Action::Options);
                        }else{
                            self.selected.clear();
                            self.toggle_sketch_card(d,true);
                        }
                    }else{
                        self.cancel_sketch_controls();
                        self.options_open=false;
                    }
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
    fn text_desk(index:usize)->(Desk,Row){
        let mut d=desk(false);
        let item=row(&d,index);
        let mut text=mousedraw_typography::Spec::at(mousedraw_typography::Point::new(21.,30.),
            d.editor.doc().width,[140,23,59],[255;3]);
        text.value="合成文字".into();
        let data=serde_json::to_string(&text).unwrap();
        d.editor.edit("合成文字图层",|doc|{
            let layer=doc.layers.iter_mut().find(|l|l.id==item.id).unwrap();
            layer.metadata.insert(mousedraw_canvas::effect::TEXT.into(),data.into());
            Ok(())
        }).unwrap();
        assert!(mousedraw_typography::read(d.editor.doc().layer(item.id).unwrap()).is_ok());
        (d,item)
    }
    fn tap(d:&mut Desk,pos:Pos2,source:Source,id:u64,time:u64){
        for (phase,add) in [(Phase::Down,0),(Phase::Up,25_000)]{
            d.event(Event::Pointer(Pointer{id,source,phase,x:pos.x*d.ppp,y:pos.y*d.ppp,
                pressure:0.7,tilt_x:0.,tilt_y:0.,azimuth:0.,buttons:1,time_us:time+add}));
        }
    }
    #[test]
    fn double_tap_edits_text_on_the_selected_thumbnail_even_if_the_pointer_number_changes(){
        for source in [Source::Pen,Source::Finger,Source::Mouse]{
            let (mut d,item)=text_desk(1);
            let before=d.editor.revision();
            let pos=item.thumb.center();
            tap(&mut d,pos,source,7,30_000);
            assert_eq!(d.editor.doc().active,item.id);
            assert!(!d.dock.layers.touch.waiting.unwrap().options);
            assert!(!d.typography.modal() && !d.dock.layers.options_open);
            tap(&mut d,pos+vec2(-2.,3.),source,8,215_000);
            assert!(d.typography.modal(),"{}",d.message);
            assert!(d.dock.layers.touch.waiting.is_none() && !d.dock.layers.options_open);
            assert_eq!(d.editor.revision(),before);
        }
    }
    #[test]
    fn only_an_active_editable_single_tap_opens_delayed_options(){
        for index in [0,1]{
            let (mut d,item)=text_desk(index);
            tap(&mut d,item.thumb.center(),Source::Pen,7,1_000_000);
            assert!(!d.dock.layers.options_open);
            d.dock.layers.touch.waiting.as_mut().unwrap().when-=DOUBLE;
            let _=d.run(Duration::from_millis(1360));
            assert_eq!(d.dock.layers.options_open,index==0);
            assert!(!d.typography.modal() && d.dock.layers.touch.waiting.is_none());
        }
    }
    #[test]
    fn second_contact_that_scrolls_cancels_or_switches_row_cannot_open_an_editor(){
        for case in 0..4{
            let (mut d,item)=text_desk(0);
            let pos=item.thumb.center();
            let below=row(&d,2).thumb.center();
            let before=order(&d);
            tap(&mut d,pos,Source::Finger,7,100_000);
            assert!(d.dock.layers.touch.waiting.is_some());
            match case{
                0=>{
                    at(&mut d,pos,Phase::Down,181_000);
                    at(&mut d,below,Phase::Move,208_000);
                    at(&mut d,below,Phase::Up,252_000);
                }
                1=>{
                    at(&mut d,pos,Phase::Down,161_000);
                    at(&mut d,pos,Phase::Cancel,164_000);
                }
                2=>tap(&mut d,below,Source::Finger,8,159_000),
                _=>d.event(Event::Focus(false)),
            }
            let _=d.run(Duration::from_secs(2));
            assert!(d.dock.layers.touch.waiting.is_none());
            assert!(!d.typography.modal() && !d.dock.layers.options_open);
            assert_eq!(order(&d),before);
        }
    }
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
    fn alt_eye_switches_without_selecting_and_repeating_the_target_restores_original_visibility(){
        let mut d=desk(false);
        let initial=d.editor.doc().active;
        let a=row(&d,1);
        let b=row(&d,2);
        let hidden=row(&d,3);
        d.editor.edit("合成隐藏层",|doc|{
            doc.layer_mut(hidden.id).unwrap().visible=false;
            Ok(())
        }).unwrap();
        let visible=|d:&Desk|d.editor.doc().layers.iter()
            .filter(|l|l.visible).map(|l|l.id).collect::<Vec<_>>();
        let before=visible(&d);
        modified_click(&mut d,a.eye.center(),false,false,true);
        assert_eq!(visible(&d),[a.id]);
        modified_click(&mut d,b.eye.center(),false,false,true);
        assert_eq!(visible(&d),[b.id]);
        modified_click(&mut d,b.eye.center(),false,false,true);
        assert_eq!(visible(&d),before);
        assert_eq!(d.editor.doc().active,initial);
        assert!(d.dock.layers.solo.is_none());
        modified_click(&mut d,b.eye.center(),false,false,true);
        modified_click(&mut d,a.eye.center(),false,false,false);
        assert!(d.dock.layers.solo.is_none());
        assert_eq!(visible(&d).len(),2);
        assert!(d.editor.undo());
        assert_eq!(visible(&d),[b.id]);
    }
    #[test]
    fn mask_preview_on_full_touch_panels_is_display_only_and_exits_on_regular_mask_press(){
        for layout in [Mode::Tablet,Mode::Float,Mode::Sketch]{
            let mut d=desk(false);
            d.choose_layout(layout);
            d.panel=true;
            d.editor.add_mask(true).unwrap();
            let before=d.editor.revision();
            let active=d.editor.doc().active;
            for i in 1..=4{let _=d.run(Duration::from_millis(100+i*20));}
            let target=row(&d,0);
            assert_eq!(target.id,active);
            let mask=target.thumb.center()+vec2(55.,0.);
            modified_click(&mut d,mask,false,false,true);
            assert!(d.mask_is_gray() && d.editor.doc().edit_mask,"{layout:?}");
            modified_click(&mut d,mask,false,false,true);
            assert!(!d.inspecting_mask() && d.editor.doc().edit_mask);
            modified_click(&mut d,mask,false,false,true);
            assert!(d.mask_is_gray());
            modified_click(&mut d,mask,false,false,false);
            assert!(!d.inspecting_mask() && d.editor.doc().edit_mask);
            assert!(d.dock.layers.selected.is_empty() && d.dock.layers.edit.is_none());
            assert_eq!(d.editor.revision(),before);
        }
    }
    #[test]
    fn selecting_a_different_mask_cannot_commit_a_quick_mask_or_change_its_target(){
        let mut d=desk(false);
        let other=row(&d,1);
        d.editor.edit("合成蒙版",|doc|{
            doc.layer_mut(other.id).unwrap().mask=Some(mousedraw_canvas::Tiles::default());
            Ok(())
        }).unwrap();
        let before=d.editor.doc().active;
        let revision=d.editor.revision();
        assert!(d.selection_command(204));
        let _=d.run(Duration::from_millis(140));
        let mask=other.thumb.center()+vec2(55.,0.);
        modified_click(&mut d,other.thumb.center(),true,false,false);
        assert!(d.selections.quick_active());
        for (ctrl,shift,alt) in [(false,false,true),(false,true,false),(true,false,false),(false,false,false)]{
            modified_click(&mut d,mask,ctrl,shift,alt);
            assert!(d.selections.quick_active());
            assert_eq!(d.editor.doc().active,before);
            assert_eq!(d.editor.revision(),revision);
        }
        assert!(d.selection_cancel());
        modified_click(&mut d,mask,false,false,true);
        assert_eq!(d.editor.doc().active,other.id);
        assert!(d.mask_is_gray());
    }
    #[test]
    fn shift_mask_targets_the_mask_without_range_selection_or_falling_through_to_source_edit(){
        let mut d=desk(false);
        let a=row(&d,1);
        d.editor.edit("合成带蒙版的图层",|doc|{
            let layer=doc.layer_mut(a.id).unwrap();
            layer.mask=Some(mousedraw_canvas::Tiles::default());
            layer.mask_enabled=true;
            Ok(())
        }).unwrap();
        let _=d.run(Duration::from_millis(140));
        let at=a.thumb.center()+vec2(55.,0.);
        modified_click(&mut d,at,false,true,false);
        assert_eq!(d.editor.doc().active,a.id);
        assert!(d.editor.doc().edit_mask && !d.editor.doc().active_layer().mask_enabled);
        modified_click(&mut d,at,false,true,false);
        assert!(d.editor.doc().active_layer().mask_enabled);
        assert!(d.dock.layers.selected.is_empty() && d.dock.layers.edit.is_none());
        assert!(!d.dock.layers.options_open);
        assert!(d.editor.undo());
        assert!(!d.editor.doc().active_layer().mask_enabled);
        d.editor.edit("锁定",|doc|{doc.active_mut().locked=true;Ok(())}).unwrap();
        modified_click(&mut d,at,false,true,false);
        assert!(!d.editor.doc().active_layer().mask_enabled);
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
    fn compact_panel_preserves_drawing_area_eye_and_add_then_swipes_open_in_either_direction(){
        fn settle(d:&mut Desk){
            for _ in 0..4{let _=d.run(Duration::from_secs_f64(d.now+0.04));}
        }
        for (layout,direction) in [(Mode::Tablet,-56.),(Mode::Float,39.)]{
            let mut d=desk(false);
            d.choose_layout(layout);
            d.panel=true;
            settle(&mut d);
            let panel=d.dock.layers.touch.panel.unwrap().1;
            assert!(panel.width()>260.);
            // Click the collapse chevron in the real full-panel title.
            let at_title=egui::pos2(panel.right()-142.5,panel.top()-79.);
            tap(&mut d,at_title,Source::Finger,2,310_000);
            settle(&mut d);
            assert!(d.pad_layer_strip());
            let slim=d.pad_strip_rect(d.context.screen_rect());
            assert_eq!(slim.width(),78.);
            assert!(d.dock.layers.touch.strip);
            let target=row(&d,1);
            assert!(target.eye.top()>=target.thumb.bottom() && target.eye.height()>=26.);
            let active=d.editor.doc().active;
            for (i,visible) in [false,true].into_iter().enumerate(){
                tap(&mut d,target.eye.center(),Source::Finger,3,500_000+i as u64*200_000);
                settle(&mut d);
                assert_eq!(d.editor.doc().layer(target.id).unwrap().visible,visible);
                assert_eq!(d.editor.doc().active,active);
            }
            let count=d.editor.doc().layers.len();
            tap(&mut d,slim.center_top()+vec2(0.,69.),Source::Finger,4,900_000);
            settle(&mut d);
            assert_eq!(d.editor.doc().layers.len(),count+1);
            assert!(d.pad_layer_strip());
            let center=d.view.rect.center()+d.view.pan;
            let before=d.editor.revision();
            tap(&mut d,center,Source::Pen,7,1_100_000);
            settle(&mut d);
            // Virtual frames can complete before the raster worker is scheduled.
            // Poll the real handoff without synthesising another pen-up or cancelling gestures.
            let limit=Instant::now()+Duration::from_secs(5);
            while d.paint.busy() {
                assert!(Instant::now()<limit,"{layout:?} tap left {} inputs queued",d.paint.backlog());
                std::thread::yield_now();
                d.paint.poll(&mut d.editor,&mut d.timing);
            }
            assert_ne!(d.editor.revision(),before,"{layout:?} tap on the exposed canvas");
            assert!(!d.shell.options.pinned && d.pad_layer_strip());
            let current=d.editor.doc().active;
            let from=row(&d,1).thumb.center();
            at(&mut d,from,Phase::Down,1_560_000);
            at(&mut d,from+vec2(direction,0.),Phase::Up,1_610_000);
            settle(&mut d);
            assert!(d.panel && !d.pad_layer_strip() && !d.dock.layers.touch.strip);
            assert_eq!(d.editor.doc().active,current);
            assert!(!d.dock.layers.options_open && d.dock.layers.touch.quick.is_none());
            assert!(d.dock.layers.touch.panel.unwrap().1.width()>260.);
        }
    }
    #[test]
    fn compact_panel_switches_edges_for_slider_and_does_not_change_other_workspaces(){
        let mut d=desk(false);
        d.shell.options.pad_layer_strip=true;
        let screen=Rect::from_min_size(egui::pos2(0.,0.),vec2(384.,640.));
        for side in [true,false]{
            d.shell.options.slider_right=Some(side);
            let bar=d.pad_strip_rect(screen);
            assert_eq!(bar.center().x<screen.center().x,side);
            assert!(screen.contains_rect(bar) && bar.height()>300.);
        }
        d.shell.options.creative=true;
        assert!(!d.pad_layer_strip());
        d.shell.options.creative=false;
        for mode in [Mode::Sketch,Mode::Desktop]{
            d.choose_layout(mode);
            d.panel=true;
            let _=d.run(Duration::from_secs_f64(d.now+0.04));
            assert!(!d.pad_layer_strip());
            assert!(d.shell.options.pad_layer_strip && d.shell.layer_strip);
        }
        d.reset_panels();
        assert!(!d.shell.options.pad_layer_strip && d.shell.layer_strip);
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
            if strip{
                assert!(!d.panel && d.dock.layers.sketch.card_for(target.id));
            }else{assert!(d.dock.layers.options_open);}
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
