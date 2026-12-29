//! Compact professional panels share a consistent header, selection
//! states and numeric controls across tablet and desktop layouts.
use crate::{dock::chrome::{Chrome,cell,glyph},widgets};
use egui::{Align2,Color32 as C,FontId,Frame,Rect,Response,Sense,Shape,Stroke,StrokeKind,Ui,pos2,vec2};
use lucide_icons::Icon;

pub(crate)fn surface(c:Chrome)->Frame{
    let base=if c.mist==C::from_rgb(41,42,46){C::from_rgb(34,34,37)}else{c.mist};
    Frame::new().corner_radius(8.).stroke(Stroke::new(1.,c.edge)).fill(base)
}
pub(crate)fn skin(ui:&mut Ui){
    let c=Chrome::from_visuals(ui.visuals());
    let dark=ui.visuals().dark_mode;
    let v=ui.visuals_mut();
    v.selection.bg_fill=c.pink;
    v.selection.stroke=Stroke::new(1.,c.accent);
    v.extreme_bg_color=c.mist;
    v.widgets.inactive.bg_fill=c.field;
    v.widgets.inactive.weak_bg_fill=if dark{c.sheet.gamma_multiply(1.14)}else{c.sheet};
    v.widgets.inactive.bg_stroke=Stroke::new(1.,c.edge);
    v.widgets.inactive.fg_stroke=Stroke::new(1.2,c.text);
    v.widgets.hovered.weak_bg_fill=c.hover;
    v.widgets.hovered.bg_stroke=Stroke::new(1.,c.grip);
    v.widgets.active.weak_bg_fill=c.pink;
    v.widgets.active.bg_stroke=Stroke::new(1.,c.accent);
    v.widgets.active.fg_stroke=Stroke::new(1.5,c.accent);
    let spacing=ui.spacing_mut();
    spacing.interact_size.y=32.;
    spacing.item_spacing=vec2(7.,7.);
    spacing.button_padding=vec2(8.,5.);
    spacing.combo_width=94.;
    spacing.icon_width=15.;
    spacing.icon_spacing=6.;
}
fn diamond(ui:&Ui,origin:egui::Pos2,r:f32,c:Chrome){
    let p=ui.painter();
    let (x,y)=(origin.x,origin.y);
    let top=origin-vec2(0.,r);
    let bottom=origin+vec2(0.,r);
    let left=origin-vec2(r,0.);
    let right=origin+vec2(r,0.);
    p.add(Shape::convex_polygon(vec![top-vec2(r*0.44,0.),left-vec2(r*0.44,0.),bottom-vec2(r*0.44,0.),right-vec2(r*0.44,0.)],c.grip,Stroke::NONE));
    p.add(Shape::convex_polygon(vec![left,top,right,bottom],c.accent,Stroke::NONE));
    p.add(Shape::convex_polygon(vec![left,top,pos2(x+r*0.5,y-r*0.5),pos2(x-r*0.5,y+r*0.5)],C::from_white_alpha(72),Stroke::NONE));
}
pub(crate)fn title(ui:&Ui,r:Rect,cn:&str,en:&str,c:Chrome){
    let p=ui.painter_at(r);
    p.hline(r.left()+3.0..=r.left()+r.width()*0.24,r.top()+1.,Stroke::new(2.8,C::from_rgb(165,39,56)));
    p.hline(r.x_range(),r.bottom()-0.5,Stroke::new(1.,c.edge));
    let offset=if r.height()<44.{22.}else{28.};
    let mid=pos2(r.left()+offset,r.center().y);
    diamond(ui,mid,if r.height()<44.{7.8}else{9.1},c);
    let text=mid+vec2(18.,0.);
    let font=FontId::proportional(if r.height()<44.{16.}else{18.});
    let name=p.text(text,Align2::LEFT_CENTER,cn,font.clone(),c.text);
    // The system CJK face bundled with a device may have only one weight.
    p.text(text+vec2(0.6,0.),Align2::LEFT_CENTER,cn,font,c.text.gamma_multiply(0.65));
    let mut x=name.right()+15.;
    if x+en.len()as f32*8.5+120.<r.right(){
        for letter in en.chars(){
            x=p.text(pos2(x,mid.y+1.),Align2::LEFT_CENTER,letter,FontId::proportional(10.5),c.sub).right()+1.5;
        }
        x+=14.;
    }
    if x<r.right()-64.{p.hline(x..=r.right()-56.,mid.y,Stroke::new(0.8,c.edge));}
}
pub(crate)fn tabs(ui:&mut Ui,r:Rect,names:&[&str],active:usize)->usize{
    let c=widgets::color(ui);
    let mut pick=active;
    ui.painter().rect_filled(r,5.,c.field);
    let width=(r.width()-6.)/names.len().max(1)as f32;
    let id=ui.next_auto_id();ui.skip_ahead_auto_ids(1);
    for (i,&name)in names.iter().enumerate(){
        let region=cell(r.left()+3.+i as f32*width,r.top()+3.,width,r.height()-6.);
        let res=ui.interact(region,id.with((name,i)),Sense::click());
        if res.clicked(){pick=i;}
        if active==i||res.hovered(){ui.painter().rect_filled(region,3.,if active==i{c.sheet}else{c.hover});}
        let color=if active==i{c.accent}else{c.text};
        let p=ui.painter_at(region);
        let font=FontId::proportional(if r.height()<32.{11.6}else{12.6});
        p.text(region.center(),Align2::CENTER_CENTER,name,font.clone(),color);
        if active==i{p.text(region.center()+vec2(0.45,0.),Align2::CENTER_CENTER,name,font,color.gamma_multiply(0.4));}
    }
    pick
}
pub(crate)fn accept(ui:&mut Ui,title:&str,width:f32,height:f32)->Response{
    let (r,res)=ui.allocate_exact_size(vec2(width,height),Sense::click());
    let c=if res.is_pointer_button_down_on(){C::from_rgb(132,22,39)}else if res.hovered(){C::from_rgb(182,36,54)}else{C::from_rgb(162,26,46)};
    let outline=Stroke::new(1.,C::from_rgb(192,68,83));
    let font=FontId::proportional(13.);
    let galley=ui.painter().layout_no_wrap(title.into(),font,C::WHITE);
    let icon=width>galley.size().x+33.;
    let start=r.center()-galley.size()*0.5+vec2(if icon{10.}else{0.},0.);
    ui.painter().rect(r,4.,c,outline,StrokeKind::Inside);
    if icon{glyph(ui,cell(start.x-22.,r.top(),18.,r.height()),Icon::Check,16.,C::WHITE);}
    ui.painter_at(r).galley(start,galley,C::WHITE);
    res
}
pub(crate)fn slider(ui:&mut Ui,title:&str,value:&mut f32,min:f32,max:f32,unit:&str)->Response{
    let (r,_)=ui.allocate_exact_size(vec2(ui.available_width().max(126.),36.),Sense::hover());
    widgets::control(ui,r,title,value,(min,max),unit,false)
}
pub(crate)fn divider(ui:&mut Ui,title:&str){
    let c=widgets::color(ui);
    let (r,_)=ui.allocate_exact_size(vec2(ui.available_width(),27.),Sense::hover());
    let pt=r.left_center()+vec2(6.,0.);
    diamond(ui,pt,5.,c);
    let size=ui.painter().text(pt+vec2(12.,0.),Align2::LEFT_CENTER,title,FontId::proportional(13.),c.text);
    if r.right()>size.right()+12.{ui.painter().hline(size.right()+9.0..=r.right(),pt.y,Stroke::new(1.,c.edge));}
}
pub(crate) fn dropdown(id:&str)->egui::ComboBox{
    egui::ComboBox::from_id_salt(id).icon(|ui,r,_,open,_|{
        let c=widgets::color(ui);
        glyph(ui,r,if open{Icon::ChevronUp}else{Icon::ChevronDown},13.,if open{c.accent}else{c.sub});
    })
}
/// Keep the whole caption clickable on touch screens, while the mark
/// itself remains the same size as the compact controls in the toolbar.
pub(crate) fn check(ui:&mut Ui,on:&mut bool,label:&str)->Response{
    let c=widgets::color(ui);
    let font=FontId::proportional(12.6);
    let text=ui.painter().layout_no_wrap(label.to_string(),font,c.text);
    let (r,mut res)=ui.allocate_exact_size(vec2(text.size().x+22.,ui.spacing().interact_size.y),Sense::click());
    if res.clicked(){*on=!*on;res.mark_changed();}
    let box_rect=Rect::from_center_size(r.left_center()+vec2(7.5,0.),vec2(15.,15.));
    let fill=if *on{C::from_rgb(220,77,94)}else if res.hovered(){c.hover}else{c.mist};
    let border=if *on{Stroke::NONE}else{Stroke::new(1.,if res.has_focus()||res.hovered(){c.accent}else{c.grip})};
    ui.painter().rect(box_rect,2.,fill,border,StrokeKind::Inside);
    if *on{glyph(ui,box_rect,Icon::Check,14.,C::WHITE);}
    ui.painter_at(r).galley(r.left_center()+vec2(21.,-text.size().y*0.5),text,c.text);
    res.widget_info(||egui::WidgetInfo::selected(egui::WidgetType::Checkbox,ui.is_enabled(),*on,label));
    res
}
