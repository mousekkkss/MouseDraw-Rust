use super::*;
use egui::{Align2,FontId,Sense,StrokeKind};
use lucide_icons::Icon;
use crate::dock::chrome::glyph;

const BRIGHT:C=C::from_rgb(240,241,244);
const DIM:C=C::from_rgb(190,191,198);
const BLUE:C=C::from_rgb(112,193,255);

fn button(ui:&mut Ui,r:Rect,key:u8,label:&str,icon:Option<Icon>,on:bool)->bool{
    let response=ui.interact(r,ui.id().with(("repeat-cell",key)),Sense::click());
    if on||response.hovered()||response.is_pointer_button_down_on(){
        ui.painter().rect_filled(r.shrink(2.),6.,if on{C::from_rgb(56,88,116)}else{C::from_gray(76)});
    }
    let middle=label.is_empty();
    let center=r.center()-vec2(0.,if middle{0.}else{9.});
    let size=r.width().min(36.)*0.66;
    let color=if on||key==9{BLUE}else{BRIGHT};
    if let Some(i)=icon{glyph(ui,Rect::from_center_size(center,Vec2::splat(size)),i,size,color);}
    else{
        let skew=if key==5{[[-7.,-8.],[11.,-8.],[7.,8.],[-11.,8.]]}
            else{[[-8.,-7.],[8.,-11.],[8.,7.],[-8.,11.]]};
        let corners=skew.map(|[x,y]|center+vec2(x,y)*(size/24.));
        for i in 0..4{ui.painter().line_segment([corners[i],corners[(i+1)%4]],Stroke::new(1.7,color));}
    }
    if !middle{
        let font=(r.width()/label.chars().count().max(1)as f32-1.).clamp(9.,13.);
        ui.painter().text(pos2(center.x,r.bottom()-16.),Align2::CENTER_CENTER,label,FontId::proportional(font),if on{BLUE}else{DIM});
    }
    response.clicked()
}
fn number(ui:&mut Ui,r:Rect,name:&str,value:&mut i32,range:[i32;2],id:u8,field:&mut Option<u8>){
    let edit=Rect::from_center_size(r.center()-vec2(0.,10.),vec2((r.width()-10.).max(22.),34.));
    let resp=ui.scope(|ui|{
        ui.style_mut().override_font_id=Some(FontId::proportional(20.));
        ui.visuals_mut().override_text_color=Some(BRIGHT);
        ui.visuals_mut().widgets.inactive.weak_bg_fill=C::from_rgb(39,40,44);
        ui.put(edit,egui::DragValue::new(value).speed(0.45).range(range[0]..=range[1]))
    }).inner;
    if resp.dragged()||resp.has_focus(){*field=Some(id);}
    ui.painter().text(pos2(r.center().x,r.bottom()-16.),Align2::CENTER_CENTER,name,FontId::proportional(13.),DIM);
    let t=(*value-range[0])as f32/(range[1]-range[0])as f32;
    let a=pos2(r.left()+7.,edit.bottom()+4.);
    let b=pos2(r.right()-7.,a.y);
    ui.painter().line_segment([a,b],Stroke::new(2.,C::from_gray(100)));
    ui.painter().line_segment([a,a+(b-a)*t],Stroke::new(2.,BLUE));
}
#[derive(Default)]
struct Action{back:bool,confirm:bool,save:bool}
impl Session{
    fn controls(&mut self,ctx:&Context,d:&Desk)->Action{
        let (width,height,slots)=match self.spec.kind{
            Kind::Symmetry|Kind::Path=>(364f32,94f32,3),
            Kind::Stitch=>(288.,82.,2),
            Kind::Tile=>(464.,88.,5),
        };
        let screen=ctx.screen_rect();
        let w=width.min((screen.width()-12.).max(160.));
        let pos=pos2(screen.center().x-w*0.5,screen.top()+28.);
        let mut action=Action::default();
        let old=self.spec.clone();
        self.field=None;
        egui::Area::new(egui::Id::new("repeat-toolbar")).order(egui::Order::Foreground)
            .fixed_pos(pos).movable(false).show(ctx,|ui|{
                let (r,_)=ui.allocate_exact_size(vec2(w,height),Sense::hover());
                self.bar=r.expand(3.);
                ui.painter().rect_filled(r.translate(vec2(0.,3.)).expand(2.),13.,C::from_black_alpha(67));
                ui.painter().rect(r,11.,C::from_rgb(49,50,54),Stroke::new(1.,C::from_gray(81)),StrokeKind::Inside);
                let pad=(w*0.145).clamp(31.,53.);
                let side=|x|Rect::from_min_size(pos2(x,r.top()+4.),vec2(pad-4.,height-8.));
                action.back=button(ui,side(r.left()+3.),0,"",Some(Icon::X),false);
                action.confirm=button(ui,side(r.right()-pad+1.),9,"",Some(Icon::Check),false);
                let step=(w-2.*pad)/slots as f32;
                let cell=|i:u8|Rect::from_min_size(pos2(r.left()+pad+i as f32*step,r.top()+5.),vec2(step,height-10.));
                let s=&mut self.spec;
                match s.kind{
                    Kind::Symmetry=>{
                        let mut n=i32::from(s.planes);
                        let mut sector=i32::from(s.sector);
                        number(ui,cell(0),"平面",&mut n,[1,128],1,&mut self.field);
                        number(ui,cell(1),"扇形",&mut sector,[1,100],2,&mut self.field);
                        s.planes=n as u16;s.sector=sector as u16;
                        if button(ui,cell(2),3,"反映",Some(Icon::FlipHorizontal2),s.reflect){s.reflect=!s.reflect;}
                    }
                    Kind::Path=>{
                        let mut n=i32::from(s.copies);let mut size=i32::from(s.size);let mut angle=i32::from(s.angle);
                        number(ui,cell(0),"副本",&mut n,[1,256],1,&mut self.field);
                        number(ui,cell(1),"尺寸",&mut size,[-100,300],2,&mut self.field);
                        number(ui,cell(2),"角度",&mut angle,[-360,360],3,&mut self.field);
                        s.copies=n as u16;s.size=size as i16;s.angle=angle as i16;
                    }
                    Kind::Stitch|Kind::Tile=>{
                        let stitch=s.kind==Kind::Stitch;
                        if button(ui,cell(0),1,if stitch{"水平镜像"}else{"横翻"},Some(Icon::FlipHorizontal2),s.mirror[0]){s.mirror[0]=!s.mirror[0];}
                        if button(ui,cell(1),2,if stitch{"垂直镜像"}else{"竖翻"},Some(Icon::FlipVertical2),s.mirror[1]){s.mirror[1]=!s.mirror[1];}
                        if !stitch{
                            if button(ui,cell(2),5,"横斜",None,s.skew[0]){s.skew[0]=!s.skew[0];}
                            if button(ui,cell(3),6,"竖斜",None,s.skew[1]){s.skew[1]=!s.skew[1];}
                            action.save=button(ui,cell(4),7,"保存",Some(Icon::Save),self.save.is_some());
                        }
                    }
                }
                if !self.warning.is_empty(){
                    let font=FontId::proportional(12.);
                    let text=ui.painter().layout(self.warning.clone(),font,BRIGHT,w-18.);
                    let banner=Rect::from_center_size(r.center()+vec2(0.,height*0.5+text.size().y*0.5+13.),text.size()+vec2(16.,8.));
                    ui.painter().rect_filled(banner,5.,C::from_black_alpha(205));
                    ui.painter().galley(banner.min+vec2(8.,4.),text,BRIGHT);
                }
            });
        if old!=self.spec{self.changed(d.now);}
        action
    }
}
impl Desk{
    pub(crate) fn repeat_ui(&mut self,ctx:&Context){
        let Some(mut s)=self.repeat.session.take()else{return;};
        let action=s.controls(ctx,self);
        if action.save{s.save_tile(self);}
        self.repeat.session=Some(s);
        if action.back{self.repeat_cancel();}
        else if action.confirm{self.repeat_accept();}
    }
}
