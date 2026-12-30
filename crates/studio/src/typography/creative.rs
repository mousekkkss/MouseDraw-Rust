//! Optional compact layout, using the same editable source, character runs,
//! font library, renderer and atomic commit as the full typography panel.
use super::*;
use crate::dock::chrome::glyph;
use egui::{Id,StrokeKind,Painter,Response};
use text::{Align,Caps,Justify};

mod canvas;
mod controls;
#[cfg(test)]
mod tests;
pub(super) use canvas::sheet;
const SURFACE:C=C::from_rgb(39,40,43);
const TEXT:C=C::from_rgb(239,240,243);
const FOCUS:C=C::from_rgb(111,194,251);
const DISABLED:C=C::from_rgb(119,124,134);

#[derive(Clone,Copy,PartialEq,Eq)]
enum Page{Input,Font,Fill,Stroke,Style,Spacing,Align,Raster}
const PAGES:[(Page,&str);7]=[
    (Page::Font,"字体"),(Page::Fill,"颜色"),(Page::Stroke,"轮廓"),(Page::Style,"格式"),
    (Page::Spacing,"间距"),(Page::Align,"左右对齐"),(Page::Raster,"转换为图片"),
];
#[derive(Default)]
pub(super) struct Bar{
    pub classic:bool,
    pub raster:bool,
    popup:Option<Page>,
    bubble:Option<Instant>,
    grab:Option<canvas::Grab>,
    sizing:bool,
    owner:Option<(Source,u64)>,
    cancelled:bool,
    query:String,
}
impl Bar{
    pub(super) fn observe(&mut self,p:Pointer){
        if self.classic{return}
        let id=(p.source,p.id);
        match p.phase{
            Phase::Down if self.owner.is_none()=>self.owner=Some(id),
            Phase::Cancel|Phase::Leave if self.owner==Some(id)=>{
                self.owner=None;
                self.cancelled=true;
            }
            Phase::Up if self.owner==Some(id)=>self.owner=None,
            _=>{}
        }
    }
    pub(super) fn dragging(&self)->bool{self.grab.is_some()||self.sizing}
    pub fn new(keyboard:bool)->Self{
        Self{popup:keyboard.then_some(Page::Input),..Default::default()}
    }
    pub fn back(&mut self)->bool{
        if self.classic{return false}
        self.popup.take().is_some()
    }
    fn toggle(&mut self,page:Page){
        self.popup=if self.popup==Some(page){None}else{Some(page)};
    }
}
fn surface(p:&Painter,r:Rect){
    for n in [5.,3.,1.]{
        p.rect_filled(r.translate(vec2(0.,2.)).expand(n),12.+n,C::from_black_alpha(17));
    }
    p.rect(r,12.,SURFACE,Stroke::new(1.,C::from_white_alpha(24)),StrokeKind::Inside);
}
fn geometry(screen:Rect)->Rect{
    let scale=(screen.height()/800.).min(screen.width()/930.).clamp(0.595,1.);
    let width=(724.*scale).min((screen.width()-16.).max(1.));
    let height=(156.*scale).min((screen.height()-12.).max(1.));
    let margin=(52.*scale).min((screen.height()-height).max(0.)*0.15);
    Rect::from_min_size(pos2(screen.center().x-width*0.5,screen.bottom()-height-margin),vec2(width,height))
}
fn overlay(screen:Rect,dock:Rect,page:Page)->Rect{
    let width=match page{
        Page::Input=>dock.width().min(616.),
        Page::Font=>410.,
        _=>324.,
    }.min((screen.width()-14.).max(1.));
    let at=if page==Page::Input{dock.center().x}
        else{
            let index=PAGES.iter().position(|v|v.0==page).unwrap_or(3);
            dock.left()+dock.width()*(index as f32+0.5)/7.
        };
    let left=(at-width*0.5).min(screen.right()-width-7.).max(screen.left()+7.);
    let h:f32=match page{
        Page::Input=>136.,Page::Font=>408.,Page::Fill=>223.,Page::Stroke=>223.,Page::Style=>139.,
        Page::Spacing=>197.,Page::Align=>169.,Page::Raster=>162.,
    };
    let bottom=dock.top()-8.;
    let height=h.min((bottom-screen.top()-6.).max(1.));
    Rect::from_min_size(pos2(left,bottom-height),vec2(width,height))
}
fn button(ui:&Ui,r:Rect,name:&str,icon:Icon,on:bool,available:bool)->Response{
    let hit=ui.interact(r,ui.id().with(name),if available{Sense::click()}else{Sense::hover()});
    if on||available&&hit.hovered(){
        ui.painter().rect_filled(r.shrink(3.),9.,if on{C::from_rgb(55,78,103)}else{C::from_white_alpha(20)});
    }
    glyph(ui,r,icon,(r.height()*0.4).clamp(18.,28.),if !available{DISABLED}else if on{FOCUS}else{TEXT});
    hit.on_hover_text(name)
}
impl Dialog{
    pub(super) fn cancel_compact_gesture(&mut self)->bool{
        if !self.creative.dragging(){return false}
        self.creative.grab=None;
        self.creative.sizing=false;
        self.creative.owner=None;
        self.creative.bubble=None;
        self.creative.cancelled=true;
        self.spec=(*self.history[self.cursor].spec).clone();
        self.selection=self.history[self.cursor].range;
        self.serial+=1;
        self.last=None;
        true
    }
    fn bar(&mut self,ui:&mut Ui,r:Rect)->bool{
        surface(ui.painter(),r);
        let scale=r.height()/156.;
        let top=r.height()*0.467;
        let side=(r.width()*0.15).min(top*0.76);
        let top_button=|x:f32|Rect::from_min_size(pos2(x,r.top()),vec2(side,top));
        let cancel=button(ui,top_button(r.left()+3.),"取消文字",Icon::X,false,true).clicked();
        if button(ui,top_button(r.left()+side+3.),"键盘",Icon::Keyboard,self.creative.popup==Some(Page::Input),true).clicked(){
            self.creative.toggle(Page::Input);
            self.focus=self.creative.popup==Some(Page::Input);
            self.reselect=self.focus;
        }
        let bottom=r.top()+top;
        let enabled=!self.locked&&!self.spec.value.trim().is_empty()&&self.saving.is_none();
        let ok=top_button(r.right()-side-3.);
        if button(ui,ok,"应用文字",Icon::Check,true,enabled).clicked()&&enabled{self.save_requested=true;}
        let old=self.spec.selected_character(self.selection).size;
        let mut size=old;
        let value_width=(57.*scale).max(37.);
        let value=Rect::from_min_max(pos2(ok.left()-value_width,r.top()),pos2(ok.left(),bottom)).shrink2(vec2(1.,6.));
        let field=ui.put(value,egui::DragValue::new(&mut size).range(1.0..=4096.).speed(1.).max_decimals(0));
        let rail=Rect::from_min_max(pos2(r.left()+side*2.+7.,r.top()),pos2(value.left()-5.,bottom));
        let hit=ui.interact(rail,ui.id().with("font-size-track"),Sense::click_and_drag());
        let track=rail.shrink2(vec2(7.,0.));
        self.creative.sizing=!self.creative.cancelled&&(hit.is_pointer_button_down_on()||field.dragged());
        if !self.creative.cancelled&&(hit.clicked()||hit.dragged()||hit.is_pointer_button_down_on()||hit.drag_stopped())
            &&let Some(q)=hit.interact_pointer_pos(){
            let t=((q.x-track.left())/track.width().max(1.)).clamp(0.,1.);
            size=(4096.*t.powi(3)).round().clamp(1.,4096.);
        }
        let y=track.center().y;
        let x=track.left()+(size/4096.).cbrt()*track.width();
        let p=ui.painter();
        p.hline(track.x_range(),y,Stroke::new(3.,C::from_gray(96)));
        p.hline(track.left()..=x,y,Stroke::new(3.,FOCUS));
        p.circle_filled(pos2(x,y),(10.*scale).max(6.),TEXT);
        if !self.creative.cancelled&&old!=size{
            self.spec.set_character(self.selection,CharacterPatch{size:Some(size),..Default::default()});
            if self.creative.sizing{self.serial+=1;}
        }
        if field.changed()||hit.dragged()||hit.clicked(){
            self.creative.bubble=Some(Instant::now()+Duration::from_millis(675));
        }
        p.hline((r.left()+9.)..=(r.right()-9.),bottom,Stroke::new(1.,C::from_white_alpha(22)));
        let stride=(r.width()-8.)/7.;
        for (i,(page,title)) in PAGES.into_iter().enumerate(){
            let x=r.left()+4.+i as f32*stride;
            let cell=Rect::from_min_max(pos2(x,bottom+2.),pos2(x+stride,r.bottom()-4.));
            let response=ui.interact(cell,ui.id().with(("type-pick",i)),Sense::click());
            let on=self.creative.popup==Some(page)||(page==Page::Raster&&self.creative.raster);
            if on||response.hovered(){p.rect_filled(cell.shrink(2.),8.,C::from_white_alpha(17));}
            let center=cell.center()-vec2(0.,12.*scale);
            let color=if on{FOCUS}else{TEXT};
            let shape=match page{
                Page::Font=>Icon::Type,Page::Fill=>Icon::Palette,Page::Stroke=>Icon::Circle,
                Page::Style=>Icon::Bold,Page::Spacing=>Icon::ArrowLeftRight,Page::Align=>Icon::AlignJustify,
                Page::Raster=>Icon::Image,Page::Input=>Icon::Keyboard,
            };
            glyph(ui,Rect::from_center_size(center,Vec2::splat(30.)),shape,(24.*scale).max(17.),color);
            let label=if stride<57.&&page==Page::Raster{"转图片"}else if stride<57.&&page==Page::Align{"对齐"}else{title};
            let font=(15.*scale).clamp(10.5,15.).min((stride-2.)/label.chars().count()as f32);
            p.text(cell.center()+vec2(0.,19.*scale),Align2::CENTER_CENTER,label,FontId::proportional(font.max(8.)),color);
            if response.on_hover_text(title).clicked(){self.creative.toggle(page);}
        }
        cancel
    }

    fn bubble(&mut self,ui:&Ui,screen:Rect){
        let Some(until)=self.creative.bubble else{return};
        let Some(left)=until.checked_duration_since(Instant::now())else{self.creative.bubble=None;return};
        let size=self.spec.selected_character(self.selection).size;
        let p=ui.painter();
        let center=screen.center_top()+vec2(0.,(screen.height()*0.116).clamp(27.,92.));
        let rect=Rect::from_center_size(center,vec2(124.,40.));
        p.rect_filled(rect,17.,C::from_black_alpha(142));
        p.text(center,Align2::CENTER_CENTER,format!("尺寸  {size:.0}"),FontId::proportional(16.),C::WHITE);
        ui.ctx().request_repaint_after(left);
    }
    pub(super) fn creative_form(&mut self,d:&mut Desk,ctx:&Context,library:&mut library::Library,clipboard:&mut Option<Character>)->bool{
        let old=self.serial;
        let mut close=false;
        let initial=self.creative.popup;
        if self.creative.cancelled||!ctx.input(|i|i.focused){
            self.cancel_compact_gesture();
            self.creative.owner=None;
        }
        let response=egui::Modal::new(Id::new("creative-type"))
            .frame(egui::Frame::NONE).backdrop_color(C::TRANSPARENT).show(ctx,|ui|{
                let (screen,_)=ui.allocate_exact_size(ctx.screen_rect().size(),Sense::hover());
                *ui.visuals_mut()=egui::Visuals::dark();
                let dock=geometry(screen);
                let popup=initial.map(|page|overlay(screen,dock,page));
                let outside=ctx.input(|i|i.pointer.any_pressed()&&i.pointer.interact_pos()
                    .is_some_and(|p|!dock.contains(p)&&!popup.is_some_and(|r|r.contains(p))));
                if outside&&initial.is_some()&&!ctx.memory(|m|m.any_popup_open()){
                    self.creative.popup=None;
                }
                self.creative_canvas(d,ui,dock,popup);
                let mut typed=false;
                close=self.bar(ui,dock);
                if let Some(page)=self.creative.popup{
                    let rect=overlay(screen,dock,page);
                    typed=self.popup(d,ui,page,rect,library,clipboard);
                }
                self.bubble(ui,screen);
                let hint=if self.locked{LOCKED}else if !self.message.is_empty(){self.message.as_str()}else{&self.preview.problem};
                if !hint.is_empty(){
                    let note=Rect::from_center_size(screen.center_top()+vec2(0.,28.),vec2((screen.width()-24.).min(488.),38.));
                    if ui.put(note,egui::Button::new(RichText::new(hint).color(TEXT)).fill(C::from_rgb(148,57,60)).truncate())
                        .on_hover_text(hint).clicked(){self.creative.popup=Some(Page::Font);}
                }
                let key=if typed{"typing"}else if ui.input(|i|i.pointer.any_down()){"drag"}else{""};
                if !self.creative.dragging(){self.record(key);}
            });
        self.creative.cancelled=false;
        let restore_input=self.reselect&&self.creative.popup==Some(Page::Input);
        if old!=self.serial||self.save_requested||restore_input||library.requested()||initial!=self.creative.popup||self.creative.classic{ctx.request_repaint();}
        if close{return false}
        if response.should_close()&&!library.picking(){return library.back()||self.creative.back()}
        true
    }
}
