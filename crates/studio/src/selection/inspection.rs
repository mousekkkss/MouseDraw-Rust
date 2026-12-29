//! Layer mask inspection never changes the working document or selection.
//! Visible COW pages keep their own texture so a pen sample only refreshes
//! a changed page. Default coverage is a set of solid runs (no bitmap).
use super::*;
use egui::{Mesh,TextureHandle,TextureOptions,epaint::Vertex};
use mousedraw_canvas::{Coord,Tile,EDGE,SIDE};
use std::{sync::{Arc,Weak},collections::HashMap};

struct Image{
    page:Weak<Tile>,step:u32,lut:([u8;3],u8),texture:TextureHandle,at:u64,
}
#[derive(Default)]
pub(super) struct Mask{
    active:Option<(u64,u64)>,images:HashMap<Coord,Image>,
}
fn shade(alpha:u16,([r,g,b],amount):([u8;3],u8))->C{
    C::from_rgba_unmultiplied(r,g,b,((u32::from(!alpha)*u32::from(amount)+32767)/65535)as u8)
}
fn image(page:&Tile,step:u32,lut:([u8;3],u8))->egui::ColorImage{
    let n=SIDE/step as usize;
    let mut out=egui::ColorImage::new([n,n],C::TRANSPARENT);
    for y in 0..n{
        let sy=(y*step as usize+step as usize/2).min(SIDE-1)*SIDE;
        let row=&page.pixels()[sy..sy+SIDE];
        for x in 0..n{
            let sx=(x*step as usize+step as usize/2).min(SIDE-1);
            out.pixels[y*n+x]=shade(row[sx][3],lut);
        }
    }
    out
}
fn quad(mesh:&mut Mesh,v:View,b:[u32;4],uv:Option<[f32;2]>,color:C){
    let [x,y,w,h]=b;
    if w==0||h==0||color==C::TRANSPARENT{return;}
    let vertices=v.corners(pos2(x as f32,y as f32),pos2((x+w)as f32,(y+h)as f32));
    let coords=uv.map_or([egui::epaint::WHITE_UV;4],|[u,t]|[pos2(0.,0.),pos2(u,0.),pos2(u,t),pos2(0.,t)]);
    let start=mesh.vertices.len() as u32;
    for (pos,uv) in vertices.into_iter().zip(coords){mesh.vertices.push(Vertex{pos,uv,color});}
    mesh.add_triangle(start,start+1,start+2);mesh.add_triangle(start,start+2,start+3);
}
fn bounds(v:View,size:Coord)->Option<[Coord;2]>{
    let r=v.rect;
    if !r.is_positive(){return None;}
    let view=Rect::from_points(&[r.left_top(),r.right_top(),r.right_bottom(),r.left_bottom()].map(|p|v.document(p)));
    let clip=view.intersect(Rect::from_min_size(Pos2::ZERO,vec2(size[0]as f32,size[1]as f32)));
    if !clip.is_positive(){return None;}
    Some([tiles::coord(clip.left()as u32,clip.top()as u32),
        [(clip.right().ceil()as u32).div_ceil(EDGE),(clip.bottom().ceil()as u32).div_ceil(EDGE)]])
}
impl Mask{
    pub(super) fn reset_graphics(&mut self){self.images.clear();}
    fn valid(&self,d:&Document,key:u64)->bool{
        self.active==Some((key,d.active))&&d.edit_mask&&d.active_layer().mask.is_some()
    }
    fn draw(&mut self,ui:&Ui,v:View,d:&Document,ppp:f32,lut:([u8;3],u8),at:u64){
        let Some([lo,hi])=bounds(v,d.dimensions())else{return;};
        let layer=d.active_layer();
        let Some(plane)=&layer.mask else{return;};
        let painter=ui.painter_at(v.rect);
        let step=(((1./(v.zoom*ppp)).floor()as u32).max(1)).next_power_of_two().min(EDGE);
        let blank=shade(layer.mask_default,lut);
        let mut runs=Mesh::default();
        let mut stride=lo[0];let mut row=lo[1];
        let edge_x=(hi[0]*EDGE).min(d.width);let edge_y=(hi[1]*EDGE).min(d.height);
        let span=|mesh:&mut Mesh,a:u32,b:u32,y:u32,z:u32|{
            let x=a*EDGE;let y=y*EDGE;
            quad(mesh,v,[x,y,(b*EDGE).min(edge_x).saturating_sub(x),(z*EDGE).min(edge_y).saturating_sub(y)],None,blank);
        };
        for (key,page) in plane.iter_rect(lo,hi){
            let [x,y]=key;
            if blank!=C::TRANSPARENT{
                if y!=row{
                    span(&mut runs,stride,hi[0],row,row+1);
                    span(&mut runs,lo[0],hi[0],row+1,y);
                    row=y;stride=lo[0];
                }
                span(&mut runs,stride,x,y,y+1);
                stride=x+1;
            }
            let [w,h]=d.tile_size(key);
            let step=if w<EDGE||h<EDGE{1}else{step};
            let cached=self.images.entry(key).or_insert_with(||Image{
                page:Arc::downgrade(page),step,lut,at,
                texture:ui.ctx().load_texture("layer-mask",image(page,step,lut),TextureOptions::NEAREST)
            });
            if cached.page.as_ptr()!=Arc::as_ptr(page)||cached.step!=step||cached.lut!=lut{
                cached.page=Arc::downgrade(page);cached.step=step;cached.lut=lut;
                cached.texture.set(image(page,step,lut),TextureOptions::NEAREST);
            }
            cached.at=at;
            let mut mesh=Mesh::with_texture(cached.texture.id());
            quad(&mut mesh,v,[x*EDGE,y*EDGE,w,h],Some([w as f32/EDGE as f32,h as f32/EDGE as f32]),C::WHITE);
            painter.add(egui::Shape::mesh(mesh));
        }
        if blank!=C::TRANSPARENT{
            span(&mut runs,stride,hi[0],row,row+1);
            span(&mut runs,lo[0],hi[0],row+1,hi[1]);
            if !runs.indices.is_empty(){painter.add(egui::Shape::mesh(runs));}
        }
        self.images.retain(|_,img|img.at==at);
    }
}
impl Desk{
    pub(crate) fn mask_display(&mut self,select:bool){
        self.finish_ink();
        if select{self.editor.edit_mask(true);}
        let d=self.editor.doc();
        if !d.edit_mask||d.active_layer().mask.is_none(){
            self.message="请先选中图层蒙版".into();return;
        }
        let active=self.selections.inspection.valid(d,self.projects.current.key);
        self.selections.inspection=Mask::default();
        if !active{self.selections.inspection.active=Some((self.projects.current.key,d.active));}
        self.message.clear();self.context.request_repaint();
    }
    pub(crate) fn inspecting_mask(&self)->bool{
        self.selections.inspection.valid(self.editor.doc(),self.projects.current.key)
    }
    pub(super) fn mask_overlay(&mut self,ui:&Ui){
        if self.selections.inspection.active.is_none(){return;}
        if !self.inspecting_mask(){self.selections.inspection=Mask::default();return;}
        if self.selections.painting(){return;}
        let s=&self.selections.settings;
        let lut=(s.quick_color,(s.quick_opacity*255.).round()as u8);
        self.selections.inspection.draw(ui,self.view,self.editor.doc(),self.ppp,lut,self.frame_count);
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn tint_is_inverse_alpha_and_exits_when_the_target_changes(){
        let mut d=Desk::new(Default::default(),false,None);
        d.editor.add_mask(true).unwrap();
        let revision=d.editor.revision();
        let lut=([253,22,32],128);
        for (v,a) in [(0,128),(32768,64),(65535,0)]{assert_eq!(shade(v,lut).a(),a);}
        d.mask_display(true);assert!(d.inspecting_mask());
        d.mask_display(false);assert!(!d.inspecting_mask());
        d.mask_display(false);assert!(d.inspecting_mask());
        assert_eq!(d.editor.revision(),revision);
        d.editor.edit_mask(false);assert!(!d.inspecting_mask());
    }
}
