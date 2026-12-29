use super::*;
use crate::geometry::overlay::{hint,node};
const BLUE:C=C::from_rgb(47,156,245);
const SELECT:C=C::from_rgb(255,200,72);
fn line(p:&Painter,corners:[Pos2;4],color:C,emphasis:bool){
    let path=egui::Shape::closed_line(corners.to_vec(),Stroke::new(if emphasis{3.}else{2.},C::from_black_alpha(110)));
    p.add(path);
    p.add(egui::Shape::closed_line(corners.to_vec(),Stroke::new(if emphasis{1.8}else{1.},color)));
}
fn label(p:&Painter,at:Pos2,text:String,bg:C,touch:bool){
    if !p.clip_rect().expand(25.).contains(at){return;}
    let font=FontId::proportional(if touch{13.}else{11.5});
    let text=p.layout_no_wrap(text,font,C::WHITE);
    let r=Rect::from_min_size(at,text.size()+vec2(10.,5.));
    p.rect_filled(r,3.,bg);
    p.galley(at+vec2(5.,2.),text,C::WHITE);
}
pub(crate) fn overlay(p:&Painter,v:&View,book:&Book,auto:&[BoxPx],picked:Option<&BTreeSet<usize>>,touch:bool){
    let bounds=|b:BoxPx|tx::rectangle(data::area(b)).map(|q|v.screen(pos(q)));
    let slices=book.kind==Kind::Slices;
    for (i,&b) in auto.iter().enumerate(){
        let quad=bounds(b);
        if !p.clip_rect().intersects(Rect::from_points(&quad)){continue;}
        p.add(egui::Shape::closed_line(quad.to_vec(),Stroke::new(0.75,C::from_gray(150))));
        if b[2]as f32*v.zoom>48.&&b[3]as f32*v.zoom>26.{
            label(p,quad[0]+vec2(2.,2.),format!("{:02}",book.items.len()+1+i),C::from_gray(115),touch);
        }
    }
    for (i,m) in book.items.iter().enumerate(){
        let active=picked.is_some_and(|s|s.contains(&i));
        if m.hidden&&!active{continue;}
        let quad=bounds(m.area);
        if !p.clip_rect().expand(25.).intersects(Rect::from_points(&quad)){continue;}
        let width=m.area[2]as f32*v.zoom;
        let color=if active{if slices{SELECT}else{BLUE}}else if slices{BLUE}else{C::from_gray(190)};
        line(p,quad,color,active);
        if m.bleed>0&&active{
            p.add(egui::Shape::closed_line(bounds(m.export_area()).to_vec(),Stroke::new(1.,C::from_rgb(227,74,103))));
        }
        if (width>21.||active)&&m.area[3]as f32*v.zoom>12.{
            let count=if slices{format!("{:02}",i+1)}else{m.name.chars().take(((width/12.)as usize).clamp(2,36)).collect()};
            let fill=if active&&slices{C::from_rgb(176,106,16)}else if active||slices{C::from_rgb(29,113,187)}else{C::from_black_alpha(160)};
            let at=quad[0]+if slices{vec2(3.,3.)}else{vec2(0.,-24.)};
            label(p,at,count,fill,touch);
        }
    }
}
impl Panel{
    pub(in crate::geometry::zones) fn board(&mut self,d:&mut Desk,ui:&mut Ui,area:Rect,touch:bool){
        if !area.is_positive(){return;}
        let body=section(ui,"page-boundaries",area);
        let p=body.painter_at(area);
        p.rect_filled(area,0.,if ui.visuals().dark_mode{C::from_rgb(25,25,28)}else{C::from_gray(185)});
        if std::mem::take(&mut self.zoom_fit){self.view.fitted=true;}
        self.view.layout(area);
        if let Some(at)=ui.input(|i|i.pointer.hover_pos()).filter(|&q|area.contains(q)){
            let scroll=ui.input(|i|i.raw_scroll_delta.y.clamp(-250.,250.));
            if scroll!=0.&&self.drag.is_none(){self.view.gesture(at,at,(scroll*0.0016).exp(),0.);}
            let hit=self.drag.as_ref().map_or_else(||self.hit(at,touch,false),|a|a.hit);
            ui.ctx().set_cursor_icon(match hit{
                Hit::Pan=>if self.drag.is_some(){CursorIcon::Grabbing}else{CursorIcon::Grab},
                Hit::Body(_)|Hit::Content=>CursorIcon::Move,Hit::Resize(0|4)=>CursorIcon::ResizeNwSe,
                Hit::Resize(2|6)=>CursorIcon::ResizeNeSw,Hit::Resize(1|5)=>CursorIcon::ResizeVertical,
                Hit::Resize(_)=>CursorIcon::ResizeHorizontal,
                Hit::Auto(_)=>CursorIcon::PointingHand,Hit::Create=>CursorIcon::Crosshair,
                Hit::Clear=>CursorIcon::Default,
            });
        }
        self.paint_proof(d,&body);
        let v=&self.view;
        let selected=Some(&self.draft.selected);
        let auto=if self.drag.is_some()||self.control.is_some(){&[][..]}else{self.auto.as_slice()};
        overlay(&p,v,&self.draft.book,auto,selected,touch);
        if let Some(item)=self.draft.current(){
            if self.tool==LayoutTool::Select&&self.draft.free(){
                for (i,a) in handles(item.area).into_iter().enumerate(){
                    if i%2==1&&item.area[2+usize::from(i==3||i==7)]as f32*v.zoom<50.{continue;}
                    let active=self.drag.as_ref().is_some_and(|t|t.hit==Hit::Resize(i));
                    node(&p,v.screen(pos(a)),if touch{5.5}else{3.8},active,false);
                }
            }
            if let Some(t)=&self.drag&&t.changed&&t.hit!=Hit::Pan{
                let [x,y,w,h]=item.area;
                let text=if let Some(style)=&self.draft.spec&&t.hit==Hit::Content{
                    format!("偏移　{:.0} , {:.0} px",style.offset[0],style.offset[1])
                }else{format!("X {x}   Y {y}     {w} × {h} px")};
                hint(&p,t.last+vec2(18.,23.),&text);
            }
        }
        if !self.proof.note.is_empty(){
            let r=area.left_bottom()+vec2(10.,-33.);
            hint(&p,r,&self.proof.note);
        }
        if self.draft.book.items.is_empty(){
            p.text(area.center_top()+vec2(0.,7.),Align2::CENTER_TOP,
                format!("在画布上拖动以新建{}",self.draft.book.kind.noun()),FontId::proportional(13.),C::from_gray(143));
        }
    }
}
