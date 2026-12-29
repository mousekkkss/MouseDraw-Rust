//! A worker-owned, bounded document proxy. The same canvas compositor is
//! used for the composite, isolated layer, synthetic sample and shelf icons.
use super::*;
use mousedraw_workset::Context as Worker;
use egui::{ColorImage,TextureOptions};
use std::time::Duration;

#[derive(Clone,Copy,PartialEq,Eq)]
enum View{Composite,Layer,Demo}
#[derive(Clone)]
struct Basis{doc:Document,scale:f64}
struct Frame{original:Option<ColorImage>,updated:ColorImage,basis:Basis}
pub(super) struct Preview{
    view:View,mat:u8,zoom:f32,pan:Vec2,loading:Option<Ticket<Frame>>,
    due:Option<f64>,original:Option<TextureHandle>,updated:Option<TextureHandle>,
    basis:Option<Basis>,error:String,
}
fn sample(plane:&Tiles,x:u32,y:u32,blank:Color)->Color{
    plane.tile(canvas::tiles::coord(x,y)).map_or(blank,|t|t.pixels()[canvas::tiles::offset(x,y)])
}
fn reduce(plane:&Tiles,from:[u32;2],to:[u32;2],blank:Color,left:&mut usize,ctx:&Worker)->Result<Tiles,String>{
    if plane.is_empty()||from==to{return Ok(plane.clone())}
    let [w,h]=to;let [ow,oh]=from;
    let mut out=Tiles::default();
    let pos=|x:u32,orig:u32,dest:u32,q:u32|((x*4+q)*orig/(dest*4)).min(orig-1);
    for j in 0..h.div_ceil(EDGE){for i in 0..w.div_ceil(EDGE){
        ctx.checkpoint()?;
        let x0=i*EDGE;let y0=j*EDGE;
        let x1=(x0+EDGE).min(w);let y1=(y0+EDGE).min(h);
        let lo=canvas::tiles::coord(pos(x0,ow,w,1),pos(y0,oh,h,1));
        let hi=canvas::tiles::coord(pos(x1-1,ow,w,3),pos(y1-1,oh,h,3));
        if plane.window(lo,hi).next().is_none(){continue}
        let mut pixels=vec![blank;PIXELS];let mut changed=false;
        for y in y0..y1{
            let top=pos(y,oh,h,1);let bottom=pos(y,oh,h,3);
            for x in x0..x1{
                let a=pos(x,ow,w,1);let b=pos(x,ow,w,3);
                let mut sums=[0u64;4];
                for (u,v) in [(a,top),(b,top),(a,bottom),(b,bottom)]{
                    let c=sample(plane,u,v,blank);
                    for n in 0..3{sums[n]+=c[n]as u64*c[3]as u64}
                    sums[3]+=c[3]as u64;
                }
                let mut color=CLEAR;
                if sums[3]>0{
                    for n in 0..3{color[n]=((sums[n]+sums[3]/2)/sums[3])as u16}
                    color[3]=((sums[3]+2)/4)as u16;
                }
                pixels[canvas::tiles::offset(x,y)]=color;changed|=color!=blank;
            }
        }
        if changed{
            *left=left.checked_sub(canvas::tiles::BYTES+128).ok_or("样式预览超出内存预算，可切换到本层或范例")?;
            out.set([i,j],canvas::Tile::from_pixels(pixels).map(Arc::new));
        }
    }}
    Ok(out)
}
fn fit(style:&mut Style,scale:f64){
    if scale==1.{return}
    for p in &mut style.items{scale_step(p,scale,true);}
}
fn demo(side:u32)->Result<Basis,String>{
    let mut doc=Document::new(side,side,canvas::Depth::Sixteen)?;
    let scale=side as f64/156.;
    let l=doc.active_mut();
    for y in 0..side{
        for x in 0..side{
            let u=(x as f64+0.5)/side as f64-0.5;let v=(y as f64+0.5)/side as f64-0.534;
            // Fold into the 36 degree sector of a star, then evaluate the
            // nearest point on its edge. The round join remains antialiased
            // at both shelf and preview sizes.
            let radius=u.hypot(v);
            let a=std::f64::consts::PI/5.;
            let angle=((u.atan2(-v)+a).rem_euclid(2.*a)-a).abs();
            let dx=angle.sin()*radius;let dy=angle.cos()*radius-0.352;
            let ax=a.sin()*0.206;let ay=a.cos()*0.206-0.352;
            let k=((dx*ax+dy*ay)/(ax*ax+ay*ay)).clamp(0.,1.);
            let sign=if dy*ax>dx*ay{1.}else{-1.};
            let shape=sign*(dx-ax*k).hypot(dy-ay*k)-0.024;
            let hole=radius-0.076;
            let alpha=((0.5-shape.max(-hole)*side as f64).clamp(0.,1.)*65535.).round()as u16;
            if alpha==0{continue}
            let t=(0.5+v-u*0.33).clamp(0.,1.);
            let c=[(63513.-t*27200.)as u16,(32000.-t*19770.)as u16,(32900.-t*9000.)as u16,alpha];
            l.pixels.row_mut(x,y,side)[0]=c;
        }
    }
    Ok(Basis{doc,scale})
}
fn basis(mut doc:Document,view:View,side:u32,budget:usize,ctx:&Worker)->Result<Basis,String>{
    if view==View::Demo{return demo(256)}
    if view==View::Layer{
        let active=doc.active;
        let keep=doc.layers.iter().filter(|l|l.id==active||doc.inside(l.id,active)).map(|l|l.id).collect::<BTreeSet<_>>();
        doc.layers.retain(|l|keep.contains(&l.id));
        let l=doc.active_mut();l.parent=None;l.clip=false;l.visible=true;doc.paper=None;
    }
    let from=doc.dimensions();
    let scale=(side as f64/doc.width.max(doc.height)as f64).min(1.);
    let to=from.map(|n|(n as f64*scale).round().max(1.)as u32);
    if scale<1.{
        let mut left=budget/2;
        for l in &mut doc.layers{
            ctx.checkpoint()?;
            l.pixels=reduce(&l.pixels,from,to,CLEAR,&mut left,ctx)?;
            if let Some(mask)=&mut l.mask{
                *mask=reduce(mask,from,to,[0,0,0,l.mask_default],&mut left,ctx)?;
            }
            if let Some(base)=l.metadata.get(canvas::vector_mask::BASE).and_then(|s|s.parse().ok())
                &&let Some(v)=doc.planes.get_mut(&canvas::vector_mask::key(l.id)){
                *v=reduce(v,from,to,[0,0,0,base],&mut left,ctx)?;
            }
            if let Ok(Some(mut style))=canvas::style::read(l){fit(&mut style,scale);canvas::style::write(l,&style)?}
        }
        doc.width=to[0];doc.height=to[1];doc.selection=None;
    }
    Ok(Basis{doc,scale})
}
type Lut=Arc<[[u16;4]]>;
fn render(doc:&Document,lut:Option<&Lut>,paper:bool,ctx:&Worker)->Result<ColorImage,String>{
    let [w,h]=doc.dimensions();
    let mut bytes=vec![0;w as usize*h as usize*4];
    for ty in 0..h.div_ceil(EDGE){for tx in 0..w.div_ceil(EDGE){
        ctx.checkpoint()?;
        let pixels=canvas::flatten_tile(doc,[tx,ty],paper);
        let [width,height]=doc.tile_size([tx,ty]);
        for y in 0..height as usize{
            let row=((ty as usize*SIDE+y)*w as usize+tx as usize*SIDE)*4;
            for x in 0..width as usize{
                let p=mousedraw_filters::icc::lookup(lut,pixels[y*SIDE+x]);
                bytes[row+x*4..row+x*4+4].copy_from_slice(&rgba8(p));
            }
        }
    }}
    Ok(ColorImage::from_rgba_unmultiplied([w as usize,h as usize],&bytes))
}
pub(super) fn thumb(draft:&Draft,ctx:&Worker)->Result<ColorImage,String>{
    let Basis{mut doc,scale}=demo(70)?;
    let mut draft=draft.clone();fit(&mut draft.style,scale);
    let active=doc.active;draft.install(&mut doc,active,false)?;
    render(&doc,None,false,ctx)
}
impl Preview{
    pub fn new(l:&Layer)->Self{
        let view=if !l.group&&l.pixels.is_empty(){View::Demo}else{View::Composite};
        Self{view,mat:0,zoom:1.,pan:Vec2::ZERO,loading:None,due:Some(0.),original:None,updated:None,basis:None,error:String::new()}
    }
    pub fn stop(&mut self){
        if let Some(ticket)=self.loading.take(){ticket.cancel()}
        self.due=None;
    }
    pub fn busy(&self)->bool{self.loading.is_some()||self.due.is_some()}
    pub fn schedule(&mut self,when:f64){
        self.stop();self.error.clear();self.due=Some(if when>0.{when+0.078}else{0.});
    }
    pub fn reset_graphics(&mut self){
        self.original=None;self.updated=None;self.basis=None;self.schedule(0.);
    }
    #[cfg(test)]
    pub fn ready(&self)->Result<bool,String>{
        if !self.error.is_empty(){Err(self.error.clone())}else{Ok(!self.busy()&&self.updated.is_some())}
    }
    fn start(&mut self,d:&Desk,edit:&Edit)->Result<(),String>{
        let view=self.view;let old=self.basis.clone();
        let doc=d.editor.doc().clone();
        let mut draft=edit.draft.clone();let link=edit.link;
        let limit=jobs::budget(d).min(144<<20);
        let side=if d.low_memory(){304}else if d.android{444}else{570};
        let lut=d.filters.display_lut(&doc);
        self.loading=Some(d.resources.queue()?.submit(Priority::Interactive,limit,move|ctx|{
            let first=old.is_none();
            let set=if let Some(old)=old{old}else{basis(doc,view,side,limit,ctx)?};
            let original=if first{Some(render(&set.doc,lut.as_ref(),view==View::Composite,ctx)?)}else{None};
            let mut edited=set.doc.clone();let active=edited.active;
            fit(&mut draft.style,set.scale);
            draft.install(&mut edited,active,link&&view==View::Composite)?;
            let updated=render(&edited,lut.as_ref(),view==View::Composite,ctx)?;
            Ok(Frame{original,updated,basis:set})
        })?);
        Ok(())
    }
    pub fn tick(&mut self,d:&Desk,edit:&Edit){
        if let Some(when)=self.due{
            if when<=d.now{
                self.due=None;
                if let Err(e)=self.start(d,edit){self.error=e}
            }else{d.context.request_repaint_after(Duration::from_secs_f64((when-d.now).min(0.1)))}
        }
        if let Some(result)=self.loading.as_mut().and_then(Ticket::try_take){
            self.loading=None;
            match result{
                Ok(frame)=>{
                    self.basis=Some(frame.basis);
                    if let Some(image)=frame.original{self.original=Some(d.context.load_texture("原效果",image,TextureOptions::LINEAR));}
                    if let Some(t)=&mut self.updated{t.set(frame.updated,TextureOptions::LINEAR)}
                    else{self.updated=Some(d.context.load_texture("图层样式",frame.updated,TextureOptions::LINEAR));}
                    self.error.clear();
                }
                Err(e)=>self.error=e,
            }
            d.context.request_repaint();
        }
    }
    pub fn show(&mut self,ui:&mut Ui,r:Rect,c:Chrome,wide:bool){
        if r.height()<87.||r.width()<100.{return}
        let short=r.height()<295.;let tiny=r.width()<258.;
        let h=if short{37.}else{56.};
        let note=if short{0.}else if r.height()<483.||r.width()<315.{36.}else{59.};
        let tabs=cell(r.left(),r.top()+2.,(r.width()-h-6.).min(360.),h-4.);
        let current=match self.view{View::Composite=>0,View::Layer=>1,View::Demo=>2};
        let chosen=crate::workbench::tabs(ui,tabs,&["合成","本层","范例"],current);
        if chosen!=current{
            self.view=match chosen{0=>View::Composite,1=>View::Layer,_=>View::Demo};
            self.reset_graphics();self.zoom=1.;self.pan=Vec2::ZERO;
        }
        if c.icon(ui,cell(r.right()-h+3.,r.top()+3.,h-6.,h-6.),"切换预览底色",Icon::Sun,16.,false).clicked(){self.mat=(self.mat+1)%4;}
        let mut before=false;
        let strip=cell(r.left(),r.bottom()-h-note,r.width(),h);
        let mut status=section(ui,"style-compare",strip);
        status.horizontal_centered(|ui|{
            ui.spacing_mut().item_spacing.x=2.;
            let side=if tiny{31.}else{(h-5.).min(45.)};
            if chrome::tool(ui,Icon::ZoomOut,"缩小样式预览",side,false,self.zoom>1.){self.zoom/=1.25}
            if chrome::action(ui,None,&format!("{:.0}%",self.zoom*100.),49.,side,true).on_hover_text("复位预览比例").clicked(){
                self.zoom=1.;self.pan=Vec2::ZERO;
            }
            if chrome::tool(ui,Icon::ZoomIn,"放大样式预览",side,false,self.zoom<12.){self.zoom*=1.25}
            if r.width()>218.&&chrome::tool(ui,Icon::Scan,"适合预览区域",side,false,true){self.zoom=1.;self.pan=Vec2::ZERO;}
            ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
                let compact=r.width()<269.;
                let hold=chrome::action(ui,Some(Icon::PanelLeft),if compact{""}else{"对比"},if compact{35.}else{65.},side,false);
                before=hold.is_pointer_button_down_on();
                hold.on_hover_text("按住显示修改前的画面");
            });
        });
        if note>0.{
            let x=r.left();let y=strip.bottom();
            ui.painter().hline(strip.x_range(),y,Stroke::new(1.,c.edge));
            let label=match self.view{View::Composite=>"当前合成图",View::Layer=>"当前图层",View::Demo=>"样式范例"};
            let text=format!("{label} · {} 位",if wide||self.view==View::Demo{16}else{8});
            let p=ui.painter_at(r);
            let end=p.text(pos2(x,y+18.),Align2::LEFT_CENTER,text,FontId::proportional(12.),c.text);
            p.text(end.right_center()+vec2(10.,0.),Align2::LEFT_CENTER,"应用时按原始尺寸计算",FontId::proportional(if tiny{10.5}else{12.}),c.sub);
            if note>40.{
                crate::dock::chrome::glyph(ui,cell(x,y+30.,13.,20.),Icon::Move,12.,c.sub);
                p.text(pos2(x+20.,y+40.),Align2::LEFT_CENTER,"双指或滚轮缩放，拖动平移",FontId::proportional(11.5),c.sub);
            }
        }
        let frame=Rect::from_min_max(pos2(r.left(),r.top()+h),pos2(r.right(),strip.top()));
        let response=ui.interact(frame,ui.id().with("style-paper"),Sense::click_and_drag());
        if response.dragged(){self.pan+=response.drag_delta()}
        if crate::widgets::double(&response){self.zoom=1.;self.pan=Vec2::ZERO}
        if response.hovered(){
            let gain=ui.input(|i|((i.raw_scroll_delta.y*0.003).exp()*i.zoom_delta()).clamp(0.5,2.));
            let at=response.hover_pos().unwrap_or(frame.center())-frame.center();
            let zoom=(self.zoom*gain).clamp(1.,12.);
            self.pan=at-(at-self.pan)*(zoom/self.zoom);self.zoom=zoom;
        }
        self.zoom=self.zoom.clamp(1.,12.);
        let painter=ui.painter_at(frame);
        let fill=match self.mat{1=>C::WHITE,2=>C::from_gray(116),3=>C::from_gray(29),_=>C::from_gray(239)};
        painter.rect_filled(frame,7.,fill);
        if self.mat==0{
            let side=(frame.width().max(frame.height())/67.).max(8.);
            for y in 0..(frame.height()/side).ceil()as usize{
                for x in (y%2..(frame.width()/side).ceil()as usize).step_by(2){
                    painter.rect_filled(cell(frame.left()+x as f32*side,frame.top()+y as f32*side,side,side),0.,C::from_gray(207));
                }
            }
        }
        if let Some(texture)=if before{self.original.as_ref()}else{self.updated.as_ref()}{
            let native=texture.size_vec2();
            let size=native*(frame.width()/native.x).min(frame.height()/native.y)*self.zoom;
            let limit=((size-frame.size())*0.5).max(Vec2::ZERO);
            self.pan=self.pan.clamp(-limit,limit);
            painter.image(texture.id(),Rect::from_center_size(frame.center()+self.pan,size),Rect::from_min_max(pos2(0.,0.),pos2(1.,1.)),C::WHITE);
        }
        if !self.error.is_empty(){
            let mut warning=section(ui,"style-proof-error",frame.shrink(8.));
            egui::Frame::new().fill(c.field).inner_margin(8.).show(&mut warning,|ui|{ui.colored_label(c.accent,&self.error);});
        }else if before||self.busy(){
            let stamp=cell(frame.left()+9.,frame.top()+9.,if before{64.}else{98.},26.);
            painter.rect_filled(stamp,4.,C::from_black_alpha(172));
            painter.text(stamp.center(),Align2::CENTER_CENTER,if before{"修改前"}else{"正在生成预览…"},FontId::proportional(12.),C::WHITE);
        }
        painter.rect_stroke(frame,7.,Stroke::new(1.,c.edge),egui::StrokeKind::Inside);
    }
}
