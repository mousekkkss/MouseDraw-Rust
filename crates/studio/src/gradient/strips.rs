//! Small textures for visible presets. Don't re-sample a noise ramp for
//! every UI redraw, and don't retain a texture per preset in a large bank.
use super::*;
use egui::{ColorImage,TextureHandle,TextureOptions};
use std::collections::VecDeque;
struct Strip{r:Ramp,fg:[u8;3],bg:[u8;3],large:bool,tex:TextureHandle,alpha:bool}
#[derive(Default)]
pub(super) struct Cache{recent:VecDeque<Strip>,icons:Vec<TextureHandle>}
const UV:Rect=Rect{min:Pos2::ZERO,max:Pos2{x:1.,y:1.}};

fn checkers(ui:&Ui,r:Rect){
    let edge=6.;
    let paper=C::from_gray(220);let light=C::from_gray(175);
    let mut m=egui::Mesh::default();
    m.add_colored_rect(r,paper);
    for j in 0..(r.height()/edge).ceil() as usize{
        for i in ((j%2)..(r.width()/edge).ceil()as usize).step_by(2){
            m.add_colored_rect(cell(r.left()+i as f32*edge,r.top()+j as f32*edge,edge,edge).intersect(r),light);
        }
    }
    ui.painter().add(Shape::mesh(m));
}
impl Cache{
    pub(super)fn paint(&mut self,d:&Desk,ui:&Ui,r:Rect,ramp:&Ramp){
        if !ui.is_rect_visible(r)||!r.is_positive(){return;}
        let large=r.width()>220.;
        let index=self.recent.iter().position(|s|s.fg==d.color&&s.bg==d.background&&s.large==large&&s.r==*ramp);
        let entry=if let Some(found)=index.and_then(|i|self.recent.remove(i)){found}else{
            let Ok(s)=resolve(d,ramp.clone()).sampler()else{return;};
            let width=if large{1024}else{208};
            let mut a=false;
            let mut img=ColorImage::new([width,1],C::TRANSPARENT);
            for (x,p) in img.pixels.iter_mut().enumerate(){
                let [r,g,b,v]=rgba8(s.color(x as f64/(width-1)as f64));
                a|=v!=255;
                *p=C::from_rgba_unmultiplied(r,g,b,v);
            }
            Strip{r:ramp.clone(),fg:d.color,bg:d.background,large,
                tex:ui.ctx().load_texture("gradient-strip",img,TextureOptions::LINEAR),alpha:a}
        };
        if entry.alpha{checkers(ui,r);}
        ui.painter().image(entry.tex.id(),r,UV,C::WHITE);
        self.recent.push_front(entry);
        self.recent.truncate(56);
    }
    pub(super)fn shapes(&mut self,ui:&mut Ui,kind:&mut Kind,side:f32){
        let c=widgets::color(ui);
        for (i,(mode,name)) in [(Kind::Linear,"线性渐变"),(Kind::Radial,"径向渐变"),(Kind::Angle,"角度渐变"),
            (Kind::Reflected,"对称渐变"),(Kind::Diamond,"菱形渐变")].into_iter().enumerate(){
            if self.icons.len()<=i{
                let mut img=ColorImage::new([40,40],C::BLACK);
                for y in 0..40{for x in 0..40{
                    let u=(x as f32-19.5)/19.5;let v=(y as f32-19.5)/19.5;
                    let t=match mode{
                        Kind::Linear=>(1.+u)*0.5,
                        Kind::Radial=>u.hypot(v)*0.82,
                        Kind::Angle=>(u.atan2(-v)/std::f32::consts::TAU).rem_euclid(1.),
                        Kind::Reflected=>u.abs(),Kind::Diamond=>u.abs()+v.abs(),
                    };
                    img.pixels[y*40+x]=C::from_gray((30.+225.*t.min(1.))as u8);
                }}
                self.icons.push(ui.ctx().load_texture("gradient-direction",img,TextureOptions::LINEAR));
            }
            let (r,click)=ui.allocate_exact_size(Vec2::splat(side),Sense::click());
            if click.clicked(){*kind=mode;}
            if mode==*kind||click.hovered(){
                let active=mode==*kind;
                ui.painter().rect(r,4.,if active{c.pink}else{c.hover},Stroke::new(1.,if active{c.accent}else{c.edge}),StrokeKind::Inside);
            }
            let dst=Rect::from_center_size(r.center(),Vec2::splat((side*0.62).round()));
            ui.painter().image(self.icons[i].id(),dst,UV,C::WHITE);
            ui.painter().rect_stroke(dst,2.,Stroke::new(0.7,c.grip),StrokeKind::Inside);
            click.on_hover_text(name);
        }
    }
}
