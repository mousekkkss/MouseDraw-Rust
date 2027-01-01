use super::*;
use egui::{ColorImage,TextureHandle,TextureOptions};
use mousedraw_canvas::{Document,EDGE,SIDE,rgba8,sample_span};
use mousedraw_composite_gpu::Lut;
use mousedraw_workset::{Context as Work,Priority,Ticket};

#[derive(Default)]
pub(super) struct Navigator{
    pub open:bool,
    at:Option<Pos2>,
    texture:Option<TextureHandle>,
    state:Option<(u64,u64)>,
    pending:Option<((u64,u64),Ticket<ColorImage>)>,
    lut:Option<Lut>,
    due:f64,
    error:Option<String>,
}
impl Navigator{
    pub fn reset_graphics(&mut self){
        self.texture=None;
        self.pending=None;
        self.state=None;
        self.lut=None;
        self.due=0.;
        self.error=None;
    }
    pub fn close(&mut self){self.open=false;self.reset_graphics();}
}

// One layer walk per sampled tile, with at most one tile row of scratch.
// On a very wide sheet two adjacent preview texels can be many tiles apart.
struct Section{
    texels:std::ops::Range<usize>,
    origin:u32,
    count:usize,
}
fn centers(width:u32,n:usize)->Vec<u32>{
    (0..n).map(|x|(((2*x+1)as u64*u64::from(width))/(2*n)as u64)as u32).collect()
}
fn sections(columns:&[u32])->Vec<Section>{
    let mut plan=Vec::new();
    let mut first=0;
    while first<columns.len(){
        let origin=columns[first];
        let mut end=first+1;
        while end<columns.len()&&columns[end]/EDGE==origin/EDGE{end+=1;}
        let count=(columns[end-1]-origin+1)as usize;
        plan.push(Section{texels:first..end,origin,count});
        first=end;
    }
    plan
}
fn preview(doc:&Document,lut:Option<&Lut>,work:&Work)->Result<ColorImage,String>{
    work.checkpoint()?;
    let factor=(288./doc.width as f64).min(196./doc.height as f64).min(1.);
    let w=(doc.width as f64*factor).round().max(1.)as usize;
    let h=(doc.height as f64*factor).round().max(1.)as usize;
    let mut pixels = Vec::new();
    pixels.try_reserve_exact(w * h).map_err(|_| "工作内存不足，暂时无法更新导航图")?;
    let convert = |color| {
        let [r,g,b,a]=rgba8(crate::display::in_proof(color,lut));
        C::from_rgba_unmultiplied(r,g,b,a)
    };
    if mousedraw_mds::sample_flat_preview(doc, [w as u32, h as u32], work, |p| pixels.push(convert(p)))? {
        work.checkpoint()?;
        debug_assert_eq!(pixels.len(), w*h);
        return Ok(ColorImage { size:[w,h], pixels });
    }
    pixels.resize(w * h, C::TRANSPARENT);
    let mut out = ColorImage { size:[w,h], pixels };
    let columns=centers(doc.width,w);
    let plan=sections(&columns);
    let mut row=[[0u16;4];SIDE];
    for (y,sy) in centers(doc.height,h).into_iter().enumerate(){
        work.checkpoint()?;
        for (i,section) in plan.iter().enumerate(){
            if i>0&&i.is_multiple_of(64){work.checkpoint()?;}
            sample_span(doc,section.origin,sy,true,&mut row[..section.count]);
            for x in section.texels.clone(){
                let offset=(columns[x]-section.origin)as usize;
                out.pixels[y*w+x]=convert(row[offset]);
            }
        }
    }
    Ok(out)
}
fn fit(r:Rect,v:&View)->Rect{
    let ratio=(r.width()/v.size.x).min(r.height()/v.size.y);
    Rect::from_center_size(r.center(),v.size*ratio)
}
pub(super) fn viewport(v:&View,frame:Rect)->Vec<Pos2>{
    let zoom=frame.width()/v.size.x;
    let mut polygon=[v.rect.left_top(),v.rect.right_top(),v.rect.right_bottom(),v.rect.left_bottom()]
        .map(|p|frame.min+v.document(p).to_vec2()*zoom).to_vec();
    // Clip against the paper on all four sides, including mirrored views.
    for (axis,edge,sign) in [(0,frame.left(),1.),(1,frame.top(),1.),(0,frame.right(),-1.),(1,frame.bottom(),-1.)]{
        let Some(&mut_start)=polygon.last()else{break};
        let mut a=mut_start;
        let mut clipped=Vec::with_capacity(8);
        for &b in &polygon{
            let from=(a[axis]-edge)*sign;
            let to=(b[axis]-edge)*sign;
            if (from>=0.)!=(to>=0.){clipped.push(a.lerp(b,from/(from-to)))}
            if to>=0.{clipped.push(b)}
            a=b;
        }
        polygon=clipped;
    }
    polygon
}

impl Desk{
    fn refresh_navigator(&mut self,ctx:&Context){
        let wanted=(self.projects.current.key,self.editor.revision());
        let lut=self.filters.display_lut(self.editor.doc());
        let nav=&mut self.creative.navigator;
        if !crate::display::same_lut(nav.lut.as_ref(),lut.as_ref()){
            nav.reset_graphics();
            nav.lut=lut.clone();
        }
        if let Some((key,ticket))=&mut nav.pending&&let Some(result)=ticket.try_take(){
            let image_key=*key;
            nav.pending=None;
            if image_key.0==wanted.0{
                match result{
                    Ok(image)=>{
                        if let Some(tex)=&mut nav.texture{tex.set(image,TextureOptions::LINEAR);}
                        else{nav.texture=Some(ctx.load_texture("creative-miniature",image,TextureOptions::LINEAR));}
                        nav.state=Some(image_key);
                        nav.error=None;
                    }
                    Err(e)=>{nav.error=Some(e);nav.state=Some(image_key);}
                }
            }
        }
        if nav.state==Some(wanted)||nav.pending.is_some()||self.input.contact.is_some()||self.paint.busy(){return}
        if self.now<nav.due{
            ctx.request_repaint_after(std::time::Duration::from_secs_f64((nav.due-self.now).min(0.4)));
            return
        }
        nav.due=self.now+0.28;
        let queued=self.resources.queue().and_then(|q| {
            let snapshot = self.editor.doc().try_history_copy().ok_or("工作内存不足，未更新导航图")?;
            q.submit(Priority::Background,2<<20,move|work| preview(&snapshot,lut.as_ref(),work))
        });
        match queued{
            Ok(ticket)=>nav.pending=Some((wanted,ticket)),
            Err(e)=>{nav.error=Some(e);nav.state=Some(wanted);}
        }
    }
    pub(super) fn navigator_ui(&mut self,ctx:&Context,screen:Rect){
        if !self.creative.navigator.open{return}
        self.refresh_navigator(ctx);
        let rail=self.creative_rail_width(screen);
        let nav=&mut self.creative.navigator;
        let size=vec2(240.,205.).min((screen.size()-vec2(24.+rail,120.)).max(vec2(166.,140.)));
        let fallback=screen.left_bottom()+vec2(18.,-size.y-20.);
        let origin=nav.at.unwrap_or(fallback).min(screen.max-size-vec2(7.,7.)).max(screen.min+vec2(7.,7.));
        let rect=bar::avoid_rail(Rect::from_min_size(origin,size),screen,rail,self.controls.left_handed);
        self.creative.bounds.push(rect);
        let ppp=self.ppp;
        let view=&mut self.view;
        let mut close=false;
        bar::island(ctx,"creative-navigator",rect,false,|ui,r|{
            let title=Rect::from_min_max(r.min+vec2(10.,2.),r.right_top()+vec2(-40.,34.));
            let drag=ui.interact(title,ui.id().with("move"),Sense::drag());
            if drag.dragged(){nav.at=Some(r.min+drag.drag_delta())}
            ui.painter().text(title.left_center()+vec2(2.,0.),Align2::LEFT_CENTER,"导航器",FontId::proportional(14.),TEXT);
            ui.painter().text(title.right_center(),Align2::RIGHT_CENTER,format!("{:.0}%",view.zoom*ppp*100.),FontId::proportional(12.),SUB);
            let exit=Rect::from_center_size(r.right_top()+vec2(-19.,18.),Vec2::splat(34.));
            close=bar::icon(ui,exit,Icon::X,"关闭导航器",false,16.).clicked();
            let well=Rect::from_min_max(r.min+vec2(9.,36.),r.max-vec2(9.,42.));
            ui.painter().rect_filled(well,4.,C::from_gray(30));
            let image=fit(well,view);
            if let Some(tex)=&nav.texture{
                ui.painter().image(tex.id(),image,Rect::from_min_max(Pos2::ZERO,pos2(1.,1.)),C::WHITE);
            }else{
                ui.painter().text(well.center(),Align2::CENTER_CENTER,if nav.error.is_some(){"轻点重试"}else{"准备预览…"},FontId::proportional(13.),SUB);
            }
            let hit=ui.interact(well,ui.id().with("navigate"),Sense::click_and_drag());
            if hit.clicked()&&nav.error.take().is_some(){nav.state=None;}
            else if !view.locked&&hit.double_clicked(){view.fit();}
            else if !view.locked&&(hit.is_pointer_button_down_on()||hit.clicked())&&let Some(p)=hit.interact_pointer_pos(){
                let coord=((image.clamp(p)-image.min)*(view.size.x/image.width())).to_pos2();
                view.gesture(view.screen(coord),view.rect.center(),1.,0.);
                view.constrain_touch();
            }
            let quad=viewport(view,image);
            if quad.len()>2{ui.painter().add(Shape::closed_line(quad,Stroke::new(1.6,C::from_rgb(248,90,89))));}
            let width=(r.width()-14.)/4.;
            for (i,(ic,name,scale)) in [(Icon::Minus,"缩小",0.8),(Icon::Maximize,"适应画布",0.),(Icon::RotateCcw,"还原角度",-1.),(Icon::Plus,"放大",1.25)].into_iter().enumerate(){
                let button=Rect::from_min_size(r.left_bottom()+vec2(7.+i as f32*width,-39.),vec2(width,36.));
                if view.locked{
                    crate::dock::chrome::glyph(ui,button,ic,17.,C::from_gray(123));
                }else if bar::icon(ui,button,ic,name,false,17.).clicked(){
                    let m=view.rect.center();
                    if scale==0.{view.fit();}
                    else if scale<0.{view.gesture(m,m,1.,-view.radians);}
                    else{view.gesture(m,m,scale,0.);}
                }
            }
        });
        if close{self.creative.navigator.close();}
    }
    #[cfg(test)]
    pub(super) fn navigator_fixture(&mut self){
        let key=(self.projects.current.key,self.editor.revision());
        if let Ok(image)=preview(self.editor.doc(),None,&Work::standalone()){
            let nav=&mut self.creative.navigator;
            nav.texture=Some(self.context.load_texture("creative-fixture",image,TextureOptions::LINEAR));
            nav.state=Some(key);
            nav.open=true;
        }
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn sampled_columns_are_exact_and_oversized_paper_skips_unsampled_tiles(){
        for width in [1,EDGE-1,EDGE,EDGE+1,317,1283,24577,262144]{
            let w=(width as usize).min(288);
            let columns=centers(width,w);
            let plan=sections(&columns);
            let mut next=0;
            let mut visited=0;
            for part in &plan{
                assert!(part.count>0&&part.count<=SIDE);
                visited+=part.count;
                for x in part.texels.clone(){
                    assert_eq!(x,next);
                    let expected=((2*x+1)*width as usize/(2*w))as u32;
                    assert_eq!(columns[x],expected);
                    assert_eq!(expected/EDGE,part.origin/EDGE);
                    assert!(((expected-part.origin)as usize)<part.count);
                    next+=1;
                }
            }
            assert_eq!(next,w);
            assert!(visited<=width as usize);
            if width==262144{assert_eq!(visited,w);}
        }
    }
    #[test]
    fn sparse_preview_and_reference_composition_match_at_tile_edges(){
        let mut d=Document::new(1057,17,mousedraw_canvas::Depth::Sixteen).unwrap();
        d.paper=None;
        for y in 0..d.height{
            for x in (0..d.width).step_by(EDGE as usize){
                let width=d.width;
                d.active_mut().pixels.row_mut(x,y,width).fill([(x*27)as u16,(y*1031)as u16,21436,35001]);
            }
        }
        let image=preview(&d,None,&Work::standalone()).unwrap();
        let [w,h]=image.size;
        let mut row=vec![[0;4];d.width as usize];
        for y in 0..h{
            let v=(2*y+1)*d.height as usize/(h*2);
            sample_span(&d,0,v as u32,true,&mut row);
            for x in 0..w{
                let [r,g,b,a]=rgba8(row[(2*x+1)*row.len()/(w*2)]);
                assert_eq!(image.pixels[y*w+x],C::from_rgba_unmultiplied(r,g,b,a));
            }
        }
    }
}

#[cfg(test)]
mod comparison;
