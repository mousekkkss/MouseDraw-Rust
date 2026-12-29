use super::*;
use egui::{ColorImage,TextureHandle,TextureOptions,Stroke,StrokeKind,Align2,FontId};

pub(super) struct Buffers{before:ColorImage,after:ColorImage,mask:ColorImage}
impl Buffers{
    pub(super) fn decode(frame:seams::Preview,ctx:&mousedraw_workset::Context)->Result<Self>{
        let size=frame.size.map(|n|n as usize);
        let full=frame.analysis.map(|n|n as usize);
        let before=ColorImage::from_rgba_unmultiplied(size,&frame.base);
        ctx.checkpoint()?;
        let after=ColorImage::from_rgba_unmultiplied(size,&frame.result);
        ctx.checkpoint()?;
        let mask=ColorImage::from_rgba_unmultiplied(full,&frame.overlay);
        Ok(Self{before,after,mask})
    }
}
pub(super) struct Images{before:TextureHandle,after:TextureHandle,mask:TextureHandle}
impl Images{
    pub(super) fn upload(ctx:&Context,b:Buffers)->Self{
        let make=|id,img|ctx.load_texture(id,img,TextureOptions::LINEAR);
        Self{before:make("scale-before",b.before),after:make("scale-after",b.after),mask:make("scale-guard",b.mask)}
    }
}

fn tint(pen:Pen)->C{
    match pen{Pen::Protect=>C::from_rgb(246,78,55),Pen::Reduce=>C::from_rgb(42,128,247),Pen::Erase=>C::from_rgb(246,246,246)}
}
impl Session{
    fn paint_mark(&self,painter:&egui::Painter,mark:&Mark){
        let mut previous=None;
        let color=tint(mark.pen).gamma_multiply(mark.opacity*self.overlay);
        let factor=self.paper.width()/self.setup.size[0]as f32;
        let skip=mark.points.len().div_ceil(2200).max(1);
        for dot in mark.points.iter().step_by(skip){
            let point=self.screen_at(dot.point);
            let width=(factor*dot.pressure*mark.size).clamp(1.,4096.);
            if let Some(prev)=previous{
                painter.line_segment([prev,point],Stroke::new(width,color));
            }else{painter.circle_filled(point,width*0.5,color);}
            previous=Some(point);
        }
    }
    pub(super) fn canvas(&mut self,ui:&mut Ui,size:Vec2,now:f64){
        let (rect,response)=ui.allocate_exact_size(size,egui::Sense::click_and_drag());
        self.layout(rect);
        self.interact(ui,&response,now);
        self.layout(rect);
        let p=ui.painter_at(rect);
        let chrome=widgets::color(ui);
        let background=if ui.visuals().dark_mode{C::from_gray(42)}else{C::from_gray(210)};
        p.rect_filled(rect,5.,background);
        let visible=self.paper.intersect(rect);
        if visible.is_positive(){
            p.rect_filled(self.paper,0.,C::from_gray(248));
            let checker=12.;
            let mut y=visible.top();
            let mut offset=false;
            while y<visible.bottom(){
                let mut x=visible.left()+if offset{checker}else{0.};
                while x<visible.right(){
                    let band=Rect::from_min_size(pos2(x,y),Vec2::splat(checker)).intersect(visible);
                    p.rect_filled(band,0.,C::from_gray(229));
                    x+=2.*checker;
                }
                offset=!offset;y+=checker;
            }
            let brush=matches!(self.tool,Tool::Brush(_));
            let original=self.compare||brush;
            if let Some(images)=&self.images{
                let uv=Rect::from_min_max(Pos2::ZERO,pos2(1.,1.));
                p.image(if original{images.before.id()}else{images.after.id()},self.paper,uv,C::WHITE);
                if brush{
                    p.image(images.mask.id(),self.area(self.q.source),uv,C::WHITE.gamma_multiply(self.overlay));
                    if let Some(Drag::Paint(mark))=&self.drag{self.paint_mark(&p.with_clip_rect(visible.intersect(self.area(self.q.source))),mark);}
                }
            }else{
                p.text(visible.center(),Align2::CENTER_CENTER,"正在准备预览",FontId::proportional(13.),C::from_gray(70));
            }
            p.rect_stroke(self.paper,0.,Stroke::new(1.,C::from_black_alpha(92)),StrokeKind::Outside);
        }
        let brush=matches!(self.tool,Tool::Brush(_));
        let target=self.area(if brush||self.compare{self.q.source}else{self.q.target});
        let accent=if brush{C::from_rgb(245,247,254)}else{C::from_rgb(45,142,244)};
        if !self.compare{
            if self.grid{
                for n in 1..3{
                    let x=target.left()+target.width()*n as f32/3.;
                    let y=target.top()+target.height()*n as f32/3.;
                    let stroke=Stroke::new(1.,C::from_white_alpha(215));
                    p.vline(x,target.y_range(),stroke);p.hline(target.x_range(),y,stroke);
                }
            }
            p.rect_stroke(target,0.,Stroke::new(2.5,C::from_black_alpha(110)),StrokeKind::Middle);
            p.rect_stroke(target,0.,Stroke::new(1.3,accent),StrokeKind::Middle);
            if self.tool==Tool::Resize{
                for i in 0..9{
                    let pos=self.screen_at(self.q.target.reference(i));
                    if i==4{p.circle_filled(pos,3.5,accent);continue;}
                    let box_rect=Rect::from_center_size(pos,Vec2::splat(8.));
                    p.rect_filled(box_rect,1.,C::WHITE);
                    p.rect_stroke(box_rect,1.,Stroke::new(1.25,accent),StrokeKind::Middle);
                }
                let anchor=self.screen_at(self.q.target.reference(self.q.anchor));
                p.circle_stroke(anchor,6.5,Stroke::new(1.5,chrome.accent));
            }
        }
        if let Tool::Brush(pen)=self.tool&&let Some(at)=self.hover.filter(|at|rect.contains(*at)){
            let r=(self.size*0.5*self.paper.width()/self.setup.size[0] as f32).clamp(2.,4096.);
            p.circle_stroke(at,r,Stroke::new(3.,C::from_black_alpha(147)));
            p.circle_stroke(at,r,Stroke::new(1.5,tint(pen)));
        }
        if self.at.is_some()||self.preview.is_some()||self.compare{
            let badge=Rect::from_min_size(rect.left_top()+vec2(8.,8.),vec2(91.,25.));
            p.rect_filled(badge,4.,C::from_black_alpha(139));
            p.text(badge.center(),Align2::CENTER_CENTER,if self.compare{"原图"}else{"更新预览中"},
                FontId::proportional(12.),C::WHITE);
        }
        if response.hovered(){ui.ctx().set_cursor_icon(match self.tool{
            Tool::Pan=>egui::CursorIcon::Grab,Tool::Brush(_)=>egui::CursorIcon::Crosshair,
            Tool::Resize=>if target.contains(self.hover.unwrap_or(rect.center())){egui::CursorIcon::Move}else{egui::CursorIcon::Default}
        });}
    }
}
