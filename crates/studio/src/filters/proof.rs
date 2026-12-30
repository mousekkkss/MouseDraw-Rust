use super::*;
#[derive(Default)]
pub(super) struct Display{
    textures:Option<[TextureHandle;2]>,
    extent:egui::Vec2,
    pub zoom:f32,
    offset:egui::Vec2,
    split:Option<f32>,
    pub before:bool,
    pub pan:bool,
    pub background:Option<C>,
    pub fixed:Option<f32>,
    pub click:Option<[f32;2]>,
}
fn upload(ctx:&Context,t:&mut Option<[TextureHandle;2]>,proof:fx::Proof){
    let size=proof.size.map(|v|v as usize);
    let images=[proof.before,proof.after].map(|pixels|
        egui::ColorImage::from_rgba_unmultiplied(size,bytemuck::cast_slice(&pixels)));
    if let Some(ts)=t{
        for (texture,data) in ts.iter_mut().zip(images){
            texture.set(data,egui::TextureOptions::LINEAR)
        }
    }else{
        *t=Some(images.map(|p|ctx.load_texture("滤镜校样",p,egui::TextureOptions::LINEAR)))
    }
}
pub(super) fn checker(ui:&Ui,area:Rect){
    let light=if ui.visuals().dark_mode{112}else{221};
    let p=ui.painter().with_clip_rect(area.intersect(ui.clip_rect()));
    p.rect_filled(area,0.,C::from_gray(light));
    let side=10.;
    for y in 0..(area.height()/side).ceil() as i32{
        let n=(area.width()/side).ceil() as i32;
        for x in ((y&1)..n).step_by(2){
            p.rect_filled(Rect::from_min_size(area.min+vec2(x as f32,y as f32)*side,vec2(side,side)),0.,C::from_gray(light-22));
        }
    }
}
impl Display{
    pub(super) fn texture(&self,before:bool)->Option<egui::TextureId>{
        Some(self.textures.as_ref()?[usize::from(!before)].id())
    }
    pub fn show_proof(&mut self,ctx:&Context,proof:fx::Proof){
        self.extent=vec2(proof.size[0] as f32,proof.size[1] as f32);
        if self.textures.is_none(){self.zoom=1.;self.offset=egui::Vec2::ZERO}
        upload(ctx,&mut self.textures,proof)
    }
    pub fn fit(&mut self){self.zoom=1.;self.offset=egui::Vec2::ZERO;self.split=None;self.before=false}
    pub(super) fn zoom_at(&mut self,area:Rect,p:egui::Pos2,factor:f32){
        let old=self.zoom.max(0.05);self.zoom=(old*factor).clamp(0.05,32.);
        let anchor=p-area.center();
        self.offset=anchor-(anchor-self.offset)*(self.zoom/old);
    }
    pub fn paint(&mut self,ui:&mut Ui,r:Rect){self.interactive(ui,r,false);}
    pub fn interactive(&mut self,ui:&mut Ui,r:Rect,editing:bool)->Option<(Rect,egui::Response)>{
        self.click=None;
        let c=Chrome::from_visuals(ui.visuals());
        ui.painter().rect_filled(r,0.,c.field);
        let Some(t)=&self.textures else{
            ui.put(Rect::from_center_size(r.center(),vec2(27.,27.)),egui::Spinner::new());
            return None
        };
        let reply=ui.interact(r,ui.id().with("filter-proof"),Sense::click_and_drag());
        if !editing&&crate::widgets::double(&reply){self.offset=egui::Vec2::ZERO;self.zoom=1.;self.split=None}
        if reply.hovered(){
            let delta=ui.input(|s|s.smooth_scroll_delta.y);
            if delta!=0.{
                let old=self.zoom;
                self.zoom=(old*(0.004*delta).exp()).clamp(0.05,32.);
                let center=ui.input(|i|i.pointer.hover_pos()).unwrap_or(r.center())-r.center();
                self.offset=center-(center-self.offset)*(self.zoom/old)
            }
        }
        if reply.dragged()||reply.is_pointer_button_down_on(){
            if self.pan||ui.input(|i|i.key_down(egui::Key::Space)){
                self.offset+=reply.drag_delta()
            }else if !editing&&let Some(p)=reply.interact_pointer_pos(){
                self.split=Some(p.x.clamp(r.left(),r.right()));
                if self.fixed.is_some(){self.fixed=Some(((p.x-r.left())/r.width()).clamp(0.,1.))}
            }
        }else{self.split=None}
        let scale=(r.width()/self.extent.x).min(r.height()/self.extent.y)*self.zoom*0.93;
        let dst=Rect::from_center_size(r.center()+self.offset,self.extent*scale);
        self.click=None;
        if reply.clicked()&&let Some(at)=reply.interact_pointer_pos()&&dst.contains(at){
            self.click=Some([(at.x-dst.left())/dst.width(),(at.y-dst.top())/dst.height()]);
        }
        let visible=dst.intersect(r);
        if !visible.is_positive(){return Some((dst,reply))}
        if let Some(fill)=self.background{ui.painter().rect_filled(visible,0.,fill);}else{checker(ui,visible);}
        let divider=self.split.or_else(||self.fixed.map(|u|r.left()+u*r.width()));
        let uv=Rect::from_min_max(pos2(0.,0.),pos2(1.,1.));
        let p=ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
        if !editing&&!self.before&&let Some(x)=divider{
            let mut left=r;left.max.x=x;
            let mut right=r;right.min.x=x;
            p.with_clip_rect(left).image(t[0].id(),dst,uv,C::WHITE);
            p.with_clip_rect(right).image(t[1].id(),dst,uv,C::WHITE);
            p.vline(x,r.y_range(),Stroke::new(1.6,C::WHITE));
        }else{
            p.image(t[usize::from(!self.before)].id(),dst,uv,C::WHITE);
        }
        Some((dst,reply))
    }
}
