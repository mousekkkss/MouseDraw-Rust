//! Layer mask inspection never changes the working document or selection.
//! Visible COW pages keep their own texture so a pen sample only refreshes
//! a changed page. Default coverage is a set of solid runs (no bitmap).
use super::*;
use egui::{Mesh,TextureHandle,TextureOptions,epaint::Vertex};
use mousedraw_canvas::{Coord,Tile,EDGE,SIDE};
use std::{sync::{Arc,Weak},collections::HashMap};

#[derive(Clone,Copy,PartialEq,Eq)]
enum MaskView{
    Overlay([u8;3],u8),
    Grayscale,
}
struct Image{
    page:Weak<Tile>,step:u32,lut:MaskView,texture:TextureHandle,at:u64,
}
#[derive(Default)]
pub(super) struct Mask{
    active:Option<(u64,u64)>,images:HashMap<Coord,Image>,
    grayscale:bool,
}
fn shade(alpha:u16,lut:MaskView)->C{
    match lut{
        MaskView::Overlay([r,g,b],amount)=>
            C::from_rgba_unmultiplied(r,g,b,((u32::from(!alpha)*u32::from(amount)+32767)/65535)as u8),
        // Show the editable coverage, even when the mask is disabled or
        // the layer has reduced opacity. Round only the display samples.
        MaskView::Grayscale=>C::from_gray(((u32::from(alpha)+128)/257)as u8),
    }
}
fn image(page:&Tile,step:u32,lut:MaskView)->egui::ColorImage{
    let n=SIDE/step as usize;
    let mut out=egui::ColorImage::new([n,n],C::TRANSPARENT);
    for y in 0..n{
        let sy=(y*step as usize+step as usize/2).min(SIDE-1);
        let row=page.row(sy);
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
    fn draw(&mut self,ui:&Ui,v:View,d:&Document,ppp:f32,lut:MaskView,at:u64){
        let Some([lo,hi])=bounds(v,d.dimensions())else{self.images.clear();return;};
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
    pub(crate) fn can_edit_layer_mask(&mut self)->bool{
        if self.selections.quick.is_some(){
            self.message="快速蒙版仍在编辑，请先应用或取消".into();
            return false;
        }
        if self.creative_selecting() || self.selection_captured() || self.selections.path.is_some()
            || self.selections.modal() || self.selections.busy(){
            self.message="请先完成当前选区操作".into();
            return false;
        }
        true
    }
    pub(crate) fn prepare_mask_target(&mut self)->bool{
        if !self.can_edit_layer_mask(){return false;}
        self.finish_ink();
        // An extra channel or RGB component owns the paint target until
        // its temporary tool and channel state are released together.
        self.end_channel_edit();
        true
    }
    pub(crate) fn mask_display(&mut self,select:bool){
        self.set_mask_view(select,false);
    }
    pub(crate) fn mask_grayscale(&mut self){
        self.set_mask_view(true,true);
    }
    fn set_mask_view(&mut self,select:bool,gray:bool){
        let d=self.editor.doc();
        if !select&&!d.edit_mask||d.active_layer().mask.is_none(){
            self.message="请先选中图层蒙版".into();return;
        }
        if !self.prepare_mask_target(){return;}
        let same=self.inspecting_mask();
        if select{self.editor.edit_mask(true);}
        let d=self.editor.doc();
        let panel=&mut self.selections.inspection;
        if same && panel.grayscale==gray{
            *panel=Mask::default();
        }else{
            if !same{panel.images.clear();}
            panel.active=Some((self.projects.current.key,d.active));
            panel.grayscale=gray;
        }
        self.message.clear();self.context.request_repaint();
    }
    pub(crate) fn mask_is_gray(&self)->bool{
        self.selections.inspection.grayscale && self.inspecting_mask()
    }
    pub(crate) fn close_mask_view(&mut self){
        if self.selections.inspection.active.is_some(){
            self.selections.inspection=Mask::default();
            self.context.request_repaint();
        }
    }
    pub(crate) fn inspecting_mask(&self)->bool{
        self.selections.inspection.valid(self.editor.doc(),self.projects.current.key)
    }
    pub(crate) fn mask_overlay(&mut self,ui:&Ui){
        if self.selections.inspection.active.is_none(){return;}
        if !self.inspecting_mask(){self.selections.inspection=Mask::default();return;}
        if self.selections.special_view(){return;}
        let s=&self.selections.settings;
        let lut=if self.selections.inspection.grayscale{
            MaskView::Grayscale
        }else{MaskView::Overlay(s.quick_color,(s.quick_opacity*255.).round()as u8)};
        self.selections.inspection.draw(ui,self.view,self.editor.doc(),self.ppp,lut,self.frame_count);
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn opaque_mask_is_drawn_below_the_symmetry_control_at_the_center_of_the_sheet(){
        fn visit(shape:&egui::Shape,mask:&mut bool,anchor:&mut bool){
            match shape{
                egui::Shape::Vec(list)=>for part in list{visit(part,mask,anchor);},
                egui::Shape::Mesh(mesh) if !mesh.vertices.is_empty()
                    && mesh.vertices.iter().all(|v|v.color==C::from_gray(137))=>{
                    *mask=true;
                }
                egui::Shape::Circle(circle) if circle.radius==5. &&
                    circle.stroke.color==C::from_rgba_unmultiplied(39,140,247,174)=>{
                    assert!(*mask,"mask would obscure the symmetry handle");
                    *anchor=true;
                }
                _=>{}
            }
        }
        let mut d=Desk::new(Default::default(),true,None);
        d.size=[1280,800];
        d.choose_layout(crate::shell::Mode::Tablet);
        d.shell.options.symmetry=mousedraw_ink::Symmetry::X;
        let _=d.run(Duration::from_millis(16));
        d.editor.edit("合成灰度蒙版",|doc|{
            let l=doc.active_mut();
            l.mask=Some(Tiles::default());
            l.mask_default=137*257;
            Ok(())
        }).unwrap();
        d.mask_grayscale();
        let (frame,_)=d.run(Duration::from_millis(32));
        let (mut seen,mut anchor)=(false,false);
        for shape in &frame.shapes{visit(&shape.shape,&mut seen,&mut anchor);}
        assert!(seen && anchor);
    }
    #[test]
    fn mask_preview_at_all_scales_keeps_row_storage_cold(){
        let mut pixels=vec![[0,0,0,62123];SIDE*SIDE];
        for y in (0..SIDE).step_by(5){pixels[y*SIDE+27][3]=444;}
        let raw=Tile::from_pixels(pixels).unwrap();
        let cold=raw.compact_rows().unwrap();
        let before=cold.buffer_bytes();
        for step in [1,2,4,8,16,32,64]{
            let render=|t:&Tile|image(t,step,MaskView::Grayscale).pixels;
            assert_eq!(render(&raw),render(&cold));
        }
        assert_eq!(cold.buffer_bytes(),before);
    }
    #[test]
    fn grayscale_uses_exact_coverage_and_an_opaque_background_without_rewriting_the_plane(){
        let values=[0,128,129,32_767,32_768,65_406,65_407,65_535];
        let mut pixels=vec![[0;4];SIDE*SIDE];
        for (pixel,v) in pixels.iter_mut().zip(values){*pixel=[0,0,0,v];}
        let page=Tile::from_pixels(pixels).unwrap();
        let gray=image(&page,1,MaskView::Grayscale);
        for (x,v) in [0,0,1,127,128,254,255,255].into_iter().enumerate(){
            assert_eq!(gray.pixels[x].to_array(),[v,v,v,255]);
            assert_eq!(page.pixels()[x][3],values[x]);
        }
        assert_eq!(shade(0,MaskView::Grayscale),C::BLACK);
        assert_eq!(shade(65535,MaskView::Grayscale),C::WHITE);
    }
    #[test]
    fn grayscale_and_tint_switch_in_place_and_cannot_follow_another_document_or_layer(){
        let mut d=Desk::new(Default::default(),true,None);
        d.editor.add_mask(true).unwrap();
        d.editor.edit("合成蒙版",|doc|{
            doc.active_mut().mask_enabled=false;
            doc.active_mut().mask_default=49321;
            Ok(())
        }).unwrap();
        let rev=d.editor.revision();
        d.mask_grayscale();
        assert!(d.mask_is_gray() && d.editor.doc().edit_mask);
        d.mask_display(false);
        assert!(!d.mask_is_gray() && d.inspecting_mask());
        d.mask_grayscale();
        assert!(d.mask_is_gray());
        let other=d.projects.current.key.wrapping_add(1);
        assert!(!d.selections.inspection.valid(d.editor.doc(),other));
        d.mask_grayscale();
        assert!(!d.inspecting_mask() && d.editor.doc().edit_mask);
        assert_eq!(d.editor.revision(),rev);
        assert!(!d.editor.doc().active_layer().mask_enabled);
        assert_eq!(d.editor.doc().active_layer().mask_default,49321);
        d.mask_grayscale();
        d.editor.edit_mask(false);
        assert!(!d.inspecting_mask());
        // Retarget before the next frame has cleaned up the previous view.
        d.mask_grayscale();
        assert!(d.mask_is_gray());
        d.editor.add_layer().unwrap();
        assert!(!d.inspecting_mask());
    }
    #[test]
    fn tint_is_inverse_alpha_and_exits_when_the_target_changes(){
        let mut d=Desk::new(Default::default(),false,None);
        d.editor.add_mask(true).unwrap();
        let revision=d.editor.revision();
        let lut=MaskView::Overlay([253,22,32],128);
        for (v,a) in [(0,128),(32768,64),(65535,0)]{assert_eq!(shade(v,lut).a(),a);}
        d.mask_display(true);assert!(d.inspecting_mask());
        d.mask_display(false);assert!(!d.inspecting_mask());
        d.mask_display(false);assert!(d.inspecting_mask());
        assert_eq!(d.editor.revision(),revision);
        d.editor.edit_mask(false);assert!(!d.inspecting_mask());
    }
}
