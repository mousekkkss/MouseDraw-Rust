//! Shared dimensions for the stack, inspector and proof columns.
use super::*;
use crate::dock::chrome::glyph;
use crate::workbench;
pub(super) fn skin(ui:&mut Ui,touch:bool){
    workbench::skin(ui);
    ui.spacing_mut().interact_size.y=if touch{43.}else{35.};
    ui.spacing_mut().item_spacing=vec2(7.,8.);
    ui.spacing_mut().button_padding=vec2(10.,6.);
    let c=Chrome::from_visuals(ui.visuals());
    let widgets=&mut ui.visuals_mut().widgets;
    widgets.inactive.weak_bg_fill=c.field;
    widgets.inactive.bg_fill=c.field;
    widgets.inactive.bg_stroke=Stroke::new(1.,c.edge);
}
pub(super) fn tool(ui:&mut Ui,kind:Icon,label:&str,side:f32,on:bool,enabled:bool)->bool{
    let c=Chrome::from_visuals(ui.visuals());
    let (r,response)=ui.allocate_exact_size(Vec2::splat(side),if enabled{Sense::click()}else{Sense::hover()});
    if on||response.hovered()&&enabled{ui.painter().rect_filled(r,5.,if on{c.pink}else{c.hover});}
    let color=if on{c.accent}else if !enabled||!ui.is_enabled(){c.sub.gamma_multiply(0.38)}else{c.sub};
    glyph(ui,r,kind,if side>31.{16.}else{14.},color);
    response.on_hover_text(label).clicked()&&enabled
}
pub(super) fn action(ui:&mut Ui,icon:Option<Icon>,title:&str,width:f32,height:f32,flat:bool)->egui::Response{
    let c=Chrome::from_visuals(ui.visuals());
    let (r,hit)=ui.allocate_exact_size(vec2(width,height),Sense::click());
    if !flat||hit.hovered(){
        let border=if flat{Stroke::NONE}else{Stroke::new(1.,c.edge)};
        ui.painter().rect(r,6.,if hit.hovered(){c.hover}else{c.mist},border,egui::StrokeKind::Inside);
    }
    let label=FontId::proportional(13.);
    let color=if hit.hovered(){c.accent}else if flat{c.sub}else{c.text};
    let text=ui.painter().layout_no_wrap(title.to_string(),label,color);
    let center=r.center().x+if icon.is_some(){11.}else{0.};
    let left=center-text.size().x*0.5;
    if let Some(icon)=icon{glyph(ui,cell(left-23.,r.top(),16.,height),icon,16.,color);}
    ui.painter_at(r).galley(pos2(left,r.center().y-text.size().y*0.5),text,color);
    hit
}
pub(super) fn rule(ui:&mut Ui,h:f32){
    let (r,_)=ui.allocate_exact_size(vec2(1.,h),Sense::hover());
    ui.painter().vline(r.center().x,r.y_range(),Stroke::new(1.,Chrome::from_visuals(ui.visuals()).edge));
}
pub(super) fn prefix(ui:&mut Ui,label:&str,width:f32,height:f32){
    let c=Chrome::from_visuals(ui.visuals());
    let (r,_)=ui.allocate_exact_size(vec2(width,height),Sense::hover());
    ui.painter_at(r).text(r.left_center(),Align2::LEFT_CENTER,label,FontId::proportional(12.5),c.sub);
}
pub(super) fn mark(ui:&Ui,c:Chrome,r:Rect,on:bool){
    let fill=if on{C::from_rgb(163,35,52)}else{c.field};
    ui.painter().rect(r,4.,fill,Stroke::new(1.,if on{C::from_rgb(177,65,83)}else{c.edge}),egui::StrokeKind::Inside);
    if on{glyph(ui,r,Icon::Check,12.,C::WHITE);}
}
pub(super) fn check(ui:&mut Ui,on:&mut bool,label:&str)->bool{
    let c=Chrome::from_visuals(ui.visuals());
    let galley=ui.painter().layout_no_wrap(label.to_string(),FontId::proportional(12.5),c.text);
    let w=(galley.size().x+31.).min(ui.max_rect().width()).max(26.);
    let (r,hit)=ui.allocate_exact_size(vec2(w,ui.spacing().interact_size.y.min(40.)),Sense::click());
    if hit.clicked(){*on=!*on;}
    mark(ui,c,Rect::from_center_size(r.left_center()+vec2(9.,0.),Vec2::splat(18.)),*on);
    ui.painter_at(r).galley(r.left_center()+vec2(25.,-galley.size().y*0.5),galley,c.text);
    if w<45.{hit.clone().on_hover_text(label);}
    hit.clicked()
}
pub(super) fn rail_button(ui:&mut Ui,label:&str,symbol:Icon,on:bool,h:f32,strong:bool)->bool{
    let c=Chrome::from_visuals(ui.visuals());
    let (area,response)=ui.allocate_exact_size(vec2(ui.available_width().max(20.),h),Sense::click());
    let ink=if on{c.accent}else if strong{c.text}else{c.sub};
    if on||response.hovered(){ui.painter().rect_filled(area,7.,if on{c.sheet}else{c.hover});}
    glyph(ui,cell(area.left()+9.,area.top(),17.,h),symbol,if strong{15.}else{13.},ink);
    let start=area.left_center()+vec2(if strong{35.}else{34.},0.);
    let painter=ui.painter_at(area);
    painter.text(start,Align2::LEFT_CENTER,label,FontId::proportional(13.),ink);
    if strong{painter.text(start+vec2(0.4,0.),Align2::LEFT_CENTER,label,FontId::proportional(13.),ink.gamma_multiply(0.5));}
    response.clicked()
}
#[derive(Debug,Clone,Copy)]
pub(super) struct Columns{pub rail:f32,pub options:f32,pub padding:f32}
impl Columns{
    pub fn fit(w:f32,fold:bool)->Self{
        let (rail,ratio,padding)=if w<775.{(169.,1.28,6.)}else if w<894.{(176.,1.27,6.)}
            else if w<1000.{(194.,1.08,11.)}else{(194.,1.08,15.)};
        let rail=if fold{0.}else{rail};
        let options=if fold{(w/2.24).max(336.)}else{((w-rail)*ratio/(ratio+1.)).max(312.)};
        Self{rail,options,padding}
    }
}
