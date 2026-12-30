
//! Device-local dividers. A live drag changes layout immediately but only a
//! completed gesture changes the saved value. Keep the canvas usable after
//! rotating the display, even when the previous window was much larger.
use super::*;
#[derive(Default,Debug,Clone,PartialEq,Serialize,Deserialize)]
#[serde(default)]
pub(crate) struct Sizes{
    strip:Option<u16>,top:Option<u16>,bottom:Option<u16>,
    #[serde(skip)]
    drag:Option<Drag>,
}
#[derive(Debug,Clone,Copy,PartialEq)]
struct Drag{edge:Edge,initial:f32,origin:f32,current:f32,screen:Rect}
#[derive(Debug,Clone,Copy,PartialEq)]
pub(crate) enum Edge{Strip,Top,Bottom}
impl Edge{
    fn title(self)->&'static str{match self{Self::Strip=>"工具栏宽度",Self::Top=>"工具选项栏高度",Self::Bottom=>"面板高度"}}
    fn bounds(self,s:Rect,available:f32)->(f32,f32,f32){
        match self{
            Self::Top=>(39.,(s.height()*0.28).floor().clamp(56.,180.),if s.height()<=690.{43.}else if cfg!(target_os="android"){51.}else{46.}),
            Self::Strip=>(46.,(s.width()*0.22).floor().clamp(79.,200.),if s.width()<=740.||s.width()<=820.&&s.height()>=s.width(){52.}else if s.width()<=920.{81.}else if cfg!(target_os="android"){92.}else{79.}),
            Self::Bottom=>(160.,(available*0.68).round().min(available-155.).max(160.),(s.height()*0.34).round().clamp(240.,405.)),
        }
    }
    fn sign(self,flipped:bool)->f32{if self==Self::Bottom||self==Self::Strip&&flipped{-1.}else{1.}}
    fn axis(self,p:egui::Pos2)->f32{if self==Self::Strip{p.x}else{p.y}}
}
pub(super) fn focus_divider(ui:&Ui,hit:&egui::Response,horizontal_axis:bool){
    if hit.clicked(){hit.request_focus();}
    if hit.has_focus(){
        ui.memory_mut(|m|m.set_focus_lock_filter(hit.id,egui::EventFilter{
            horizontal_arrows:horizontal_axis,vertical_arrows:!horizontal_axis,..Default::default()
        }));
    }
}
pub(super) fn valid_drag_pos(p:egui::Pos2)->bool{
    p.is_finite() && p!=pos2(-2000.,-2000.) && p.x.abs()<1e5 && p.y.abs()<1e5
}
impl Sizes{
    pub(super) fn validate(&mut self){
        for (v,low,high) in [(&mut self.strip,46,200),(&mut self.top,39,180),(&mut self.bottom,160,1440)]{
            *v=v.map(|p|p.clamp(low,high));
        }
    }
    fn store(&mut self,edge:Edge,value:Option<f32>){
        let target=match edge{Edge::Top=>&mut self.top,Edge::Strip=>&mut self.strip,Edge::Bottom=>&mut self.bottom};
        *target=value.map(|v|v.round()as u16);
    }
    pub(crate) fn length(&self,edge:Edge,screen:Rect,available:f32)->f32{
        let (low,high,default)=edge.bounds(screen,available);
        let fixed=match edge{Edge::Top=>self.top,Edge::Strip=>self.strip,Edge::Bottom=>self.bottom};
        let drag=self.drag.filter(|d|d.edge==edge&&d.screen==screen);
        drag.map(|d|d.current).unwrap_or_else(||fixed.map_or(default,f32::from)).clamp(low,high)
    }
    pub(crate) fn divider(&mut self,ui:&Ui,edge:Edge,box_rect:Rect,available:f32,flipped:bool,c:Chrome){
        let col=edge==Edge::Strip;
        let s=ui.ctx().screen_rect();
        let (low,high,_)=edge.bounds(s,available);
        let value=self.length(edge,s,available);
        let x=if flipped{box_rect.left()}else{box_rect.right()-5.};
        let y=if edge==Edge::Top{box_rect.bottom()-4.}else{box_rect.top()};
        let r=if col{cell(x,box_rect.top(),5.,box_rect.height())}else{cell(box_rect.left(),y,box_rect.width(),4.)};
        let hit=ui.interact(r,ui.make_persistent_id(edge.title()),Sense::click_and_drag())
            .on_hover_cursor(if col{CursorIcon::ResizeHorizontal}else{CursorIcon::ResizeVertical});
        focus_divider(ui,&hit,col);
        let sign=edge.sign(flipped);
        if hit.drag_started()&&let Some(p)=ui.input(|i|i.pointer.press_origin()){
            self.drag=Some(Drag{edge,initial:value,origin:edge.axis(p),current:value,screen:s});
            hit.request_focus();
        }
        let active=self.drag.is_some_and(|d|d.edge==edge);
        if let Some(mut d)=self.drag.filter(|d|d.edge==edge){
            if d.screen!=s||ui.input(|i|!i.focused||i.key_pressed(Key::Escape)){
                self.drag=None;
            }else{
                if let Some(p)=hit.interact_pointer_pos(){
                    d.current=(d.initial+(edge.axis(p)-d.origin)*sign).round().clamp(low,high);
                    self.drag=Some(d);
                }
                if hit.drag_stopped()||!ui.input(|i|i.pointer.primary_down()){
                    self.drag=None;
                    if hit.drag_stopped()&&hit.interact_pointer_pos().is_some_and(|p|valid_drag_pos(p)){
                        self.store(edge,Some(d.current));
                    }
                }else{
                    let off=match edge{Edge::Strip=>vec2(34.*sign,0.),Edge::Top=>vec2(0.,28.),Edge::Bottom=>vec2(0.,-28.)};
                    let center=r.center()+off;
                    let p=ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip,hit.id));
                    p.rect_filled(Rect::from_center_size(center,vec2(62.,26.)),6.,C::from_black_alpha(216));
                    p.text(center,egui::Align2::CENTER_CENTER,format!("{} px",d.current),egui::FontId::proportional(12.),C::WHITE);
                }
            }
            ui.ctx().request_repaint();
        }
        if crate::widgets::double(&hit)||hit.has_focus()&&ui.input(|i|i.key_pressed(Key::Home)||i.key_pressed(Key::Enter)){
            self.store(edge,None);
            ui.ctx().request_repaint();
        }else if !active&&hit.has_focus(){
            let step=ui.input(|i|{
                let (minus,plus)=if col{(Key::ArrowLeft,Key::ArrowRight)}else{(Key::ArrowUp,Key::ArrowDown)};
                let direction=i32::from(i.key_pressed(plus))-i32::from(i.key_pressed(minus));
                direction as f32*sign*if i.modifiers.shift{10.}else{1.}
            });
            if step!=0.{self.store(edge,Some((value+step).clamp(low,high)));ui.ctx().request_repaint();}
        }
        let hot=active||hit.hovered()||hit.has_focus();
        let at=if col{pos2(if flipped{r.left()+1.5}else{r.right()-1.5},r.center().y)}
            else{pos2(r.center().x,if edge==Edge::Top{r.bottom()-1.5}else{r.top()+1.5})};
        if hot{ui.painter().rect_filled(r,0.,c.accent.gamma_multiply(0.38));}
        let grip=if col{vec2(3.,32.)}else{vec2(36.,3.)};
        ui.painter().rect_filled(Rect::from_center_size(at,grip),1.,if hot{c.accent}else{c.grip});
        hit.on_hover_text(format!("{} · 拖动调整，双击还原",edge.title()));
    }
    pub(crate) fn columns(width:f32)->usize{(((width-7.)/33.).floor()as usize).clamp(1,5)}
    pub(super) fn dismiss(&mut self){self.drag=None;}
    pub(super) fn dragging(&self)->bool{self.drag.is_some()}
    pub(super) fn resized(&self,frame:Rect)->bool{self.drag.is_some_and(|d|d.screen!=frame)}
}

impl Dock{
    pub(super) fn bottom(&mut self,d:&mut Desk,ctx:&Context,c:Chrome){
        let available=ctx.available_rect().height();
        let current=self.layout.sizes.length(Edge::Bottom,ctx.screen_rect(),available);
        let p=egui::TopBottomPanel::bottom("bottom-workspace")
            .exact_height(current).frame(Frame::NONE.fill(c.edge)).show_separator_line(false).show(ctx,|ui|{
                let bounds=ui.max_rect();
                let r=Rect::from_min_max(bounds.min+vec2(0.,4.),bounds.max);
                let rail=cell(if self.reversed{r.right()-RAIL}else{r.left()},r.top(),RAIL,r.height());
                let x=if self.reversed{r.left()}else{rail.right()};
                let content=cell(x,r.top(),r.width()-RAIL,r.height());
                self.scrollable_rail(ui,d,rail,true,c);
                self.groups(ui,d,content,c);
                self.layout.sizes.divider(ui,Edge::Bottom,bounds,available,false,c);
            });
        self.panel_rect=Some(p.response.rect);
    }
    pub(super) fn scrollable_rail(&mut self,ui:&mut Ui,d:&mut Desk,r:Rect,expanded:bool,c:Chrome){
        let height=if expanded{280.}else{384.};
        ui.painter().rect_filled(r,0.,c.mist);
        if height<=r.height(){self.rail(ui,d,r,expanded,c);return;}
        let mut section=section(ui,"rail-scroll-pane",r);
        egui::ScrollArea::vertical().id_salt("rail-scroll").auto_shrink([false,false])
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show(&mut section,|ui|{
                let rect=cell(r.left(),ui.min_rect().top(),r.width(),height);
                ui.set_min_height(height);
                self.rail(ui,d,rect,expanded,c);
            });
    }
    fn pane(&mut self,ui:&mut Ui,d:&mut Desk,r:Rect,c:Chrome,g:Group,open:bool){
        ui.painter().rect_filled(r,0.,c.sheet);
        self.header(ui,d,r,g,open,c);
        let body=Rect::from_min_max(r.min+vec2(0.,HEADER),r.max);
        if open&&body.is_positive(){
            if g==Group::Layers{self.lower_pane(ui,d,body,c);}
            else{self.upper_pane(ui,d,body,c,g);}
        }
    }
    pub(super) fn columns(&mut self,ui:&mut Ui,d:&mut Desk,r:Rect,c:Chrome){
        let w=r.width()-4.;
        let h=r.height();
        if w>=761.&&!self.layout.hidden.iter().any(|&v|v){
            let third=((w-4.)/3.24).floor();
            for (i,g)in [Group::Color,Group::Properties,Group::Layers].into_iter().enumerate(){
                let x=r.left()+i as f32*(third+4.);
                let width=if i<2{third}else{r.right()-x};
                self.pane(ui,d,cell(x,r.top(),width,h),c,g,true);
            }
            return;
        }
        let left=(w/2.19).floor();
        let right=w-left;
        if self.layout.hidden==[true,true]{
            self.pane(ui,d,cell(r.left(),r.top(),left,HEADER),c,Group::Color,false);
            self.pane(ui,d,cell(r.right()-right,r.top(),right,HEADER),c,Group::Properties,false);
            self.pane(ui,d,cell(r.left(),r.top()+HEADER+4.,r.width(),h-HEADER-4.),c,Group::Layers,true);
        }else{
            let color=!self.layout.hidden[0]&&(self.focus!=Group::Properties||self.layout.hidden[1]);
            let first=if color{h-4.-HEADER}else{HEADER};
            self.pane(ui,d,cell(r.left(),r.top(),left,first),c,Group::Color,color);
            self.pane(ui,d,cell(r.left(),r.top()+first+4.,left,h-4.-first),c,Group::Properties,!color);
            self.pane(ui,d,cell(r.right()-right,r.top(),right,h),c,Group::Layers,true);
        }
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    use egui::{Event,Modifiers,PointerButton,Pos2};
    use crate::shell::Mode;
    use std::time::Duration;
    fn frame(d:&mut Desk){
        let _=d.run(Duration::from_secs_f64(d.now+1./120.));
    }
    fn fixture(size:[u32;2])->Desk{
        let mut d=Desk::new(Default::default(),false,None);
        d.size=size;d.choose_layout(Mode::Desktop);d.panel=true;
        for _ in 0..4{frame(&mut d);}
        d
    }
    fn move_to(d:&mut Desk,p:Pos2){
        d.raw.events.push(Event::PointerMoved(p));frame(d);
    }
    fn press(d:&mut Desk,p:Pos2,pressed:bool){
        d.raw.events.push(Event::PointerButton{pos:p,button:PointerButton::Primary,pressed,modifiers:Modifiers::NONE});
        frame(d);
    }
    #[test]
    fn limits_follow_screen_without_overwriting_saved_dimensions(){
        let mut state=Sizes::default();
        let small=cell(0.,0.,760.,540.);
        let large=cell(0.,0.,1366.,810.);
        state.store(Edge::Strip,Some(190.));
        state.store(Edge::Top,Some(179.));
        state.store(Edge::Bottom,Some(700.));
        assert_eq!(state.length(Edge::Strip,small,0.),167.);
        assert_eq!(state.length(Edge::Top,small,0.),151.);
        assert_eq!(state.length(Edge::Bottom,small,420.),265.);
        assert_eq!(state.length(Edge::Strip,large,0.),190.);
        assert_eq!(state.length(Edge::Top,large,0.),179.);
        assert_eq!(state.length(Edge::Bottom,large,1200.),700.);
        for (width,n) in [(46.,1),(72.,1),(79.,2),(106.,3),(139.,4),(172.,5),(200.,5)]{
            assert_eq!(Sizes::columns(width),n);
        }
        let saved=serde_json::to_string(&state).unwrap();
        assert_eq!(state,serde_json::from_str::<Sizes>(&saved).unwrap());
    }
    #[test]
    fn drag_previews_columns_commits_once_and_double_click_restores(){
        let mut d=fixture([1664,940]);
        let rev=d.editor.revision();
        let start=pos2(77.,390.);
        assert_eq!(d.view.rect.left(),79.);
        move_to(&mut d,start);press(&mut d,start,true);
        let to=start+vec2(38.,0.);
        move_to(&mut d,to);frame(&mut d);
        assert_eq!(d.dock.layout.sizes.strip,None);
        assert_eq!(d.view.rect.left(),117.);
        press(&mut d,to,false);frame(&mut d);
        assert_eq!(d.dock.layout.sizes.strip,Some(117));
        for _ in 0..2{press(&mut d,to,true);press(&mut d,to,false);}
        frame(&mut d);
        assert_eq!(d.dock.layout.sizes.strip,None);
        assert_eq!(d.view.rect.left(),79.);
        assert_eq!(d.editor.revision(),rev);
    }
    #[test]
    fn keyboard_resize_preserves_focus_across_consecutive_steps(){
        let mut d=fixture([1440,800]);
        let p=pos2(77.,330.);
        move_to(&mut d,p);press(&mut d,p,true);press(&mut d,p,false);frame(&mut d);
        for (key,shift,w) in [(Key::ArrowRight,false,80.),(Key::ArrowRight,true,90.),(Key::ArrowLeft,false,89.),(Key::Home,false,79.)]{
            let modifiers=Modifiers{shift,..Default::default()};
            d.raw.modifiers=modifiers;
            for pressed in [true,false]{
                d.raw.events.push(Event::Key{key,physical_key:None,pressed,repeat:false,modifiers});
                frame(&mut d);
            }
            assert_eq!(d.view.rect.left(),w,"{key:?}");
        }
    }
    #[test]
    fn cancel_packet_reverts_both_sidebars_without_changing_preferences(){
        let mut d=fixture([1664,940]);
        let saved=serde_json::to_string(&d.dock.layout).unwrap();
        let bounds=d.view.rect;
        for (start,sign) in [(pos2(bounds.left()-2.,322.),1.),(pos2(bounds.right()+2.,322.),-1.)]{
            move_to(&mut d,start);
            press(&mut d,start,true);
            move_to(&mut d,start+vec2(50.*sign,0.));frame(&mut d);
            assert!(d.view.rect.width()<bounds.width()-36.);
            assert_eq!(serde_json::to_string(&d.dock.layout).unwrap(),saved);
            let out=pos2(-2000.,-2000.);
            d.raw.events.push(Event::PointerMoved(out));
            d.raw.events.push(Event::PointerButton{pos:out,button:PointerButton::Primary,pressed:false,modifiers:Modifiers::NONE});
            d.raw.events.push(Event::PointerGone);
            frame(&mut d);frame(&mut d);
            assert_eq!(d.view.rect,bounds);
            assert_eq!(serde_json::to_string(&d.dock.layout).unwrap(),saved);
        }
    }
    #[test]
    fn changing_orientation_or_cancelling_discards_the_active_resize(){
        let mut d=fixture([1280,800]);
        let start=pos2(580.,93.);
        let end=start+vec2(0.,55.);
        move_to(&mut d,start);press(&mut d,start,true);move_to(&mut d,end);frame(&mut d);
        assert_eq!(d.view.rect.top(),150.);
        d.raw.events.push(Event::Key{key:Key::Escape,physical_key:None,pressed:true,repeat:false,modifiers:Modifiers::NONE});
        frame(&mut d);press(&mut d,end,false);frame(&mut d);
        assert_eq!(d.view.rect.top(),95.);
        move_to(&mut d,start);press(&mut d,start,true);move_to(&mut d,end);
        d.size=[800,1280];frame(&mut d);press(&mut d,end,false);frame(&mut d);
        assert_eq!(d.dock.layout.sizes.top,None);
        assert!(d.dock.layout.sizes.drag.is_none());
        assert_eq!(d.view.rect.left(),52.);
        let panel=d.dock.panel_rect.unwrap();
        assert_eq!(panel.height(),405.);
        assert!((panel.top()-d.view.rect.bottom()).abs()<1.);
    }
    #[test]
    fn dock_groups_restore_independent_heights_and_on_rotate_reserve_canvas_space(){
        let mut d=fixture([1000,1366]);
        let mut layout=d.dock.layout.clone();
        for (page,size)in [(Tab::Properties,183.),(Tab::Info,211.),(Tab::Library,233.),(Tab::Adjust,146.)]{
            layout.tabs.select(page);
            let idx=layout.middle().0;
            *layout.size_slot(idx)=Some(size);
        }
        let mut restored=serde_json::from_str::<Layout>(&serde_json::to_string(&layout).unwrap()).unwrap().validated();
        for (page,size)in [(Tab::Properties,183.),(Tab::Info,211.),(Tab::Library,233.),(Tab::Adjust,146.)]{
            restored.tabs.select(page);
            assert_eq!(restored.tracks(840.,Group::Properties)[1].height,size);
        }
        let at=pos2(410.,d.dock.panel_rect.unwrap().top()+2.);
        let next=at+vec2(0.,66.);
        move_to(&mut d,at);press(&mut d,at,true);move_to(&mut d,next);press(&mut d,next,false);frame(&mut d);
        assert_eq!(d.dock.layout.sizes.bottom,Some(339));
        d.size.swap(0,1);frame(&mut d);frame(&mut d);
        assert!(d.dock.panel_rect.unwrap().width()<360.);
        assert!(d.view.rect.width()>760.);
        d.size.swap(0,1);frame(&mut d);frame(&mut d);
        assert_eq!(d.dock.panel_rect.unwrap().height(),339.);
    }
}
#[cfg(test)]
impl Desk{
    pub(crate) fn workspace_example(&mut self){
        self.dock.layout.sizes.store(Edge::Strip,Some(55.));
        self.dock.layout.sizes.store(Edge::Top,Some(88.));
        self.dock.layout.sizes.store(Edge::Bottom,Some(350.));
        self.panel=true;
    }
}
