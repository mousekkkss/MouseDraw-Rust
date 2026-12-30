//! A single, non-modal palette is attached to the desktop rail. It never
//! consumes canvas width or alters the fitted view. Other layouts keep
//! their own windows, and detached panels do not share the pin setting.
use super::*;
use crate::shell::Mode;
use egui::{Align, Area, Layout as Flow, Order, StrokeKind, Vec2};

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(super) enum Page { History, Actions, Brushes, Color }
use Page::*;

impl Page {
    fn name(self) -> &'static str {
        match self {
            History => "历史记录",
            Actions => "动作",
            Brushes => "笔刷",
            Color => "精确调色",
        }
    }
    fn height(self, h: f32) -> f32 {
        match self {
            History => (h*0.78).min(535.),
            Actions => (h*0.88).min(642.),
            Brushes | Color => h.min(735.),
        }
    }
    fn min_body(self) -> f32 {
        match self {
            History => 336.,
            Actions => 282.,
            Brushes => 310.,
            Color => 359.,
        }
    }
}

fn bounds(screen:Rect,panel:Rect,reversed:bool,page:Page) -> Rect {
    let bottom = panel.width() > screen.width()*0.73
        && panel.bottom() >= screen.bottom()-55.
        && panel.height() < screen.height()*0.68;
    if bottom {
        let w = (panel.width()*0.48).clamp(270.,390.).min((screen.width()-24.).max(1.));
        let h = if matches!(page, History|Actions) {
            (screen.height()*0.45).min(480.)
        } else {
            (screen.height()*0.53).min(600.)
        };
        let h = h.min((panel.top()-screen.top()-60.).max(1.));
        let left = if reversed { panel.right()-w } else { panel.left() };
        return cell(left.clamp(screen.left(),screen.right()-w),panel.top()-h,w,h);
    }
    let room = if reversed {screen.right()-panel.right()} else {panel.left()-screen.left()};
    // A narrow or extra-wide dock can leave less than a working column.
    // In that case the palette covers the groups but keeps the rail free.
    let inset = if room < 254. { (panel.width()-RAIL).max(0.) } else {0.};
    let edge = if reversed {panel.right()-inset} else {panel.left()+inset};
    let w = (screen.width()*0.23).clamp(290.,362.)
        .min((room+inset-12.).max(1.)).min(screen.width());
    let h = page.height(panel.height()).min(screen.height()).max(1.);
    let left = if reversed { edge } else {edge-w};
    cell(left.clamp(screen.left(),screen.right()-w),panel.top().clamp(screen.top(),screen.bottom()-h),w,h)
}

impl Desk {
    pub(crate) fn side_docked(&self) -> bool {
        self.shell.active_layout==Mode::Desktop && self.shell.options.rail
            && !self.shell.options.overlay && !self.focus && !self.gallery.open
    }

    fn open_pages(&self) -> [(Page,bool);4] {
        [(History,self.history_open),(Actions,self.actions.palette_open()),
            (Brushes,self.brush_open),(Color,self.dock.colors.precise)]
    }

    /// Commands and toolbar buttons can request a new page between
    /// frames. Prefer the newly requested one, retaining the old page
    /// only when there is no other request.
    fn pick_page(&mut self) -> Option<Page> {
        let active=self.dock.side;
        let pages=self.open_pages();
        let next=pages.iter().find(|(page,on)| *on&&Some(*page)!=active)
            .or_else(||pages.iter().find(|(_,on)|*on)).map(|(page,_)|*page);
        self.retain_page(next);
        next
    }

    fn retain_page(&mut self, page:Option<Page>) {
        if page!=Some(History){self.history_open=false;}
        if page!=Some(Actions)&&self.actions.palette_open(){self.actions.hide_palette();}
        if page!=Some(Brushes){self.brush_open=false;}
        if page!=Some(Color){self.dock.colors.precise=false;}
        self.dock.side=page;
    }

    fn dismiss_side(&mut self) -> bool {
        if !self.side_docked()||!self.open_pages().iter().any(|(_,v)|*v){return false;}
        self.retain_page(None);
        self.context.request_repaint();
        true
    }

    pub(crate) fn escape_side_palette(&mut self) -> bool {
        if self.input.contact.is_some()||self.input.ui.is_some()||self.context.wants_keyboard_input()
            ||self.catalogue.studio||self.catalogue.pen_open||self.actions.modal()
            ||self.actions.recording()||self.history_tools.modal()||self.shell.settings
            ||self.projects.modal()||self.lan.open||self.shortcuts.modal()
            ||self.materials.modal()||self.close||self.ime.active(){return false;}
        self.dismiss_side()
    }

    pub(crate) fn canvas_side_press(&mut self) {
        if !self.dock.layout.side_pinned {
            self.dismiss_side();
        }
    }

    fn side_body(&mut self, ui:&mut Ui, page:Page) {
        ui.spacing_mut().item_spacing=vec2(5.,5.);
        match page {
            History=>self.history_palette(ui),
            Actions=>self.action_palette(ui),
            Brushes=>self.brush_palette(ui,self.dock.layout.side_pinned),
            Color=>{
                let mut colors=std::mem::take(&mut self.dock.colors);
                colors.precise_body(ui,self);
                self.dock.colors=colors;
            }
        }
    }

    pub(super) fn desktop_palette(&mut self, ctx:&Context, panel:Rect, c:Chrome){
        if !self.side_docked(){self.dock.side=None;return;}
        let Some(page)=self.pick_page() else{return;};
        if (page==Brushes&&self.catalogue.studio)||(page==History&&self.history_tools.modal()){
            return;
        }
        if !self.panel {
            self.panel=true;
            ctx.request_repaint();
        }
        let reversed=self.controls.left_handed;
        let r=bounds(ctx.screen_rect(),panel,reversed,page);
        if r.width()<60.||r.height()<45.{return;}
        let mut close=false;
        let mut jump=None;
        let icon_size=29.;
        let pin=self.dock.layout.side_pinned;
        Area::new("desktop-rail-palette".into())
            .order(Order::Middle).fixed_pos(r.min).default_size(r.size())
            .constrain(false).movable(false).fade_in(false).show(ctx,|ui|{
                ui.set_min_size(r.size());
                ui.set_max_size(r.size());
                let shadow=if reversed{4.}else{-4.};
                for (spread,alpha) in [(9.,8),(5.,12),(2.,21)] {
                    ui.painter().rect_filled(r.expand(spread).translate(vec2(shadow,5.)),3.,C::from_black_alpha(alpha));
                }
                ui.painter().rect(r,0.,c.sheet,Stroke::new(1.,c.edge),StrokeKind::Inside);
                let header=cell(r.left()+1.,r.top()+1.,r.width()-2.,HEADER);
                ui.painter().rect_filled(header,0.,c.mist);
                let group:&[Page]=match page{
                    History|Actions=>&[History,Actions],
                    Brushes=>&[Brushes],
                    Color=>&[Color],
                };
                let mut x=header.left();
                let limit=header.right()-2.*icon_size-3.;
                for &tab in group{
                    let width=(tab.name().chars().count() as f32*13.+22.).min((limit-x).max(0.));
                    let target=cell(x,header.top(),width,HEADER);
                    let response=ui.interact(target,ui.make_persistent_id(tab.name()),Sense::click());
                    if page==tab{
                        ui.painter().rect_filled(target,0.,c.sheet);
                        ui.painter().rect_filled(cell(x,header.top(),width,2.),0.,c.accent);
                    }else if response.hovered(){
                        ui.painter().rect_filled(target,0.,c.hover);
                    }
                    center(ui,target,tab.name(),12.5,if page==tab{c.text}else{c.sub});
                    if response.clicked()&&tab!=page {jump=Some(tab);}
                    x+=width;
                }
                if limit>x{
                    let grip=cell(x,header.top(),limit-x,HEADER);
                    let hit=ui.interact(grip,ui.id().with("fold"),Sense::click());
                    if crate::widgets::double(&hit){close=true;}
                }
                let btn=|n:f32|cell(header.right()-icon_size*n,header.top(),icon_size,HEADER);
                if c.icon(ui,btn(2.),if pin{"取消固定侧面板"}else{"固定侧面板"},Icon::Pin,15.,pin).clicked(){
                    self.dock.layout.side_pinned=!pin;
                    ctx.request_repaint();
                }
                let arrow=if reversed{Icon::ChevronsLeft}else{Icon::ChevronsRight};
                if c.icon(ui,btn(1.),"收起侧面板",arrow,16.,false).clicked(){close=true;}
                let rect=Rect::from_min_max(header.left_bottom()+vec2(7.,7.),r.max-vec2(8.,8.));
                if rect.is_positive() {
                    let mut target=section(ui,"rail-content",rect);
                    let size=rect.size().max(Vec2::new(259.,page.min_body()));
                    if size==rect.size(){
                        self.side_body(&mut target,page);
                    }else{
                        egui::ScrollArea::both().id_salt(page.name()).auto_shrink([false,false])
                            .show(&mut target,|ui|{
                                ui.allocate_ui_with_layout(size,Flow::top_down(Align::Min),|ui|{
                                    ui.set_width(size.x);
                                    ui.set_height(size.y);
                                    self.side_body(ui,page);
                                });
                            });
                    }
                }
            });
        if close{self.dismiss_side();}
        else if let Some(next)=jump{
            self.retain_page(None);
            if next==History {self.history_open=true;}
            else {self.actions_command(401);}
            ctx.request_repaint();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Event, Phase, Pointer, Source};
    use std::time::Duration;

    fn refresh(d:&mut Desk,start:u64) {
        for i in 0..4 {
            let _=d.run(Duration::from_millis(start+i*17));
        }
    }
    fn scene()->Desk {
        let mut d=Desk::new(Default::default(),false,None);
        d.size=[1440,880];
        d.panel=true;
        refresh(&mut d,0);
        d
    }
    fn pen(d:&mut Desk,phase:Phase,p:egui::Pos2,t:u64) {
        d.event(Event::Pointer(Pointer{
            id:4,source:Source::Pen,phase,buttons:1,x:p.x,y:p.y,time_us:t,
            pressure:0.82,tilt_x:0.,tilt_y:0.,azimuth:0.,
        }));
    }
    fn placed(d:&Desk)->Rect {
        bounds(d.context.screen_rect(),d.dock.panel_rect.unwrap(),d.controls.left_handed,d.dock.side.unwrap())
    }

    #[test]
    fn rail_geometry_matches_the_work_area_including_left_handed_and_portrait() {
        let screen=cell(10.,8.,1440.,900.);
        let right=cell(1100.,103.,350.,771.);
        let left=cell(10.,103.,350.,771.);
        for page in [History,Actions,Brushes,Color] {
            let r=bounds(screen,right,false,page);
            let l=bounds(screen,left,true,page);
            assert!((r.size()-l.size()).length()<0.001);
            assert_eq!(r.top(),right.top());
            assert!((r.right()-right.left()).abs()<0.001);
            assert_eq!(l.left(),left.right());
            assert!((l.width()-331.2).abs()<0.001);
            let portrait=cell(0.,0.,768.,1112.);
            let panel=cell(79.,703.,689.,375.);
            let p=bounds(portrait,panel,false,page);
            assert!(portrait.contains_rect(p));
            assert_eq!(p.bottom(),panel.top());
            assert_eq!(p.left(),panel.left());
            let small=bounds(cell(0.,0.,810.,440.),cell(164.,90.,646.,316.),false,page);
            assert!(small.width()>=270.);
            assert!(small.right()<=810.-RAIL);
        }
    }

    #[test]
    fn switching_commands_has_one_palette_and_escape_respects_input() {
        let mut d=scene();
        let view=d.view.rect;
        d.history_open=true;
        refresh(&mut d,80);
        assert_eq!(d.dock.side,Some(History));
        assert!(!d.in_canvas(placed(&d).center()));
        assert!(d.run_command(314));
        refresh(&mut d,160);
        assert!(!d.history_open&&d.brush_open);
        assert_eq!(d.dock.side,Some(Brushes));
        assert!(d.run_command(315));
        refresh(&mut d,240);
        assert!(d.dock.colors.precise&&!d.brush_open);
        assert_eq!(d.view.rect,view);
        d.input.ui=Some((Source::Pen,4,egui::PointerButton::Primary));
        assert!(!d.escape_side_palette());
        d.input.ui=None;
        d.dock.layout.side_pinned=true;
        assert!(d.escape_side_palette());
        assert!(!d.dock.colors.precise);
        assert!(d.dock.layout.side_pinned);
        assert!(!d.escape_side_palette());
    }

    #[test]
    fn canvas_press_closes_only_unpinned_palette_and_sends_the_same_contact_to_ink() {
        for pinned in [false,true] {
            let mut d=scene();
            d.history_open=true;
            d.dock.layout.side_pinned=pinned;
            refresh(&mut d,80);
            let at=d.view.rect.center();
            assert!(d.in_canvas(at));
            let old=d.editor.revision();
            pen(&mut d,Phase::Down,at,180_000);
            assert!(d.editor.drawing());
            assert_eq!(d.history_open,pinned);
            pen(&mut d,Phase::Up,at+vec2(34.,5.),187_000);
            d.finish_ink();
            assert_ne!(d.editor.revision(),old);
            assert_eq!(d.editor.history_cursor(),1);
            let encoded=serde_json::to_value(&d.dock.layout).unwrap();
            let layout:super::super::Layout=serde_json::from_value(encoded).unwrap();
            assert_eq!(layout.side_pinned,pinned);
        }
    }

    #[test]
    fn other_layouts_and_detached_panels_keep_independent_state() {
        let mut d=scene();
        d.history_open=true;
        d.shell.options.overlay=true;
        d.canvas_side_press();
        assert!(d.history_open&&!d.side_docked());
        d.shell.options.overlay=false;
        for mode in [Mode::Float,Mode::Tablet,Mode::Sketch] {
            d.shell.active_layout=mode;
            d.canvas_side_press();
            assert!(d.history_open&&!d.side_docked());
        }
    }
}
