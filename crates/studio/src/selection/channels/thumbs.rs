
//! Channel thumbnails share one merged sample for RGB and its three
//! components. Extra planes are read directly and only when visible.
use super::*;
use mousedraw_canvas::{mul,rgba8};
use std::collections::BTreeMap;
use egui::{ColorImage,TextureHandle,TextureOptions,StrokeKind};
use mousedraw_workset::Context as WorkContext;
use crate::dock::chrome::{Chrome,cell,label,end};

#[derive(Clone,Copy,Eq,PartialEq,Ord,PartialOrd,Debug)]
pub(super) enum Item{Bits(u8),Extra(usize),Mask(u64)}
#[derive(Clone,Copy,Eq,PartialEq)]
struct Revision{project:u64,version:u64,color:bool}
#[derive(Default)]
pub(in crate::selection) struct Thumbs{
    items:BTreeMap<Item,(Revision,TextureHandle,u64)>,
    wanted:BTreeSet<Item>,job:Option<Ticket<Batch>>,key:Option<Revision>,
    last:u64,error:String,
}
type Batch=Vec<(Item,ColorImage)>;
const COMPONENTS:[u8;4]=[7,1,2,4];
fn size(doc:&Document)->[usize;2]{
    let k=(94./doc.width as f32).min(64./doc.height as f32);
    [(doc.width as f32*k).round().clamp(1.,94.)as usize,(doc.height as f32*k).round().clamp(1.,64.)as usize]
}
fn source_coord(i:usize,n:usize,dim:u32)->u32{
    (((i*2+1)as u64*dim as u64)/(n*2)as u64)as u32
}
fn on_white([r,g,b,a]:Color)->[u8;3]{
    let [r,g,b,_]=rgba8([r,g,b,0].map(|v|!mul(!v,a)));
    [r,g,b]
}
fn components(rgb:[u8;3],colored:bool)->[C;4]{
    let [r,g,b]=rgb;
    [C::from_rgb(r,g,b),
        if colored{C::from_rgb(r,0,0)}else{C::from_gray(r)},
        if colored{C::from_rgb(0,g,0)}else{C::from_gray(g)},
        if colored{C::from_rgb(0,0,b)}else{C::from_gray(b)}]
}
fn render(doc:&Document,items:&BTreeSet<Item>,color:bool,ctx:&WorkContext)->Result<Batch,String>{
    let [w,h]=size(doc);
    let x:Vec<_>=(0..w).map(|i|source_coord(i,w,doc.width)).collect();
    let mut batch=Vec::new();
    if items.iter().any(|k|matches!(k,Item::Bits(_))){
        let source=mask::Reader::new(doc,Source::Merged)?;
        let mut all=COMPONENTS.map(|_|ColorImage::new([w,h],C::BLACK));
        for j in 0..h{
            ctx.checkpoint()?;
            let y=source_coord(j,h,doc.height);
            for (i,&x) in x.iter().enumerate(){
                let rgb=on_white(source.sample([x,y]));
                for (v,c) in all.iter_mut().zip(components(rgb,color)){
                    v.pixels[j*w+i]=c;
                }
            }
        }
        batch.extend(COMPONENTS.into_iter().zip(all).map(|(bits,img)|(Item::Bits(bits),img)));
    }
    for &key in items{
        let (tiles,base)=match key{
            Item::Bits(_)=>continue,
            Item::Extra(i)=>(doc.planes.get(&format!("mds1.plane.{i}")).ok_or("找不到附加通道")?,0),
            Item::Mask(id)=>{
                let l=doc.layer(id).ok_or("找不到蒙版图层")?;
                (l.mask.as_ref().ok_or("图层没有蒙版")?,l.mask_default)
            }
        };
        let mut img=ColorImage::new([w,h],C::BLACK);
        for j in 0..h{
            ctx.checkpoint()?;
            let y=source_coord(j,h,doc.height);
            for (i,&x)in x.iter().enumerate(){
                let a=tiles.tile(tiles::coord(x,y)).map_or(base,|t|t.pixels()[tiles::offset(x,y)][3]);
                img.pixels[j*w+i]=C::from_gray(((u32::from(a)+128)/257)as u8);
            }
        }
        batch.push((key,img));
    }
    Ok(batch)
}
impl Thumbs{
    pub(super) fn prune(&mut self,frame:u64){
        if self.last.saturating_add(1)<frame&&self.key.is_some(){*self=Self::default();}
    }
    pub(super) fn update(&mut self,d:&Desk){
        let key=Revision{project:d.projects.current.key,version:d.editor.revision(),color:d.selections.channels.colored};
        if self.last!=d.frame_count{self.wanted.clear();self.last=d.frame_count;}
        if self.key!=Some(key){
            if self.key.is_none_or(|old|old.project!=key.project){self.items.clear();}
            self.job=None;self.error.clear();self.key=Some(key);
        }
        if let Some(done)=self.job.as_mut().and_then(Ticket::try_take){
            self.job=None;
            match done{
                Ok(batch)=>for (pair,img)in batch{
                    let tex=d.context.load_texture("通道预览",img,TextureOptions::LINEAR);
                    self.items.insert(pair,(key,tex,self.last));
                }
                Err(e)=>self.error=e,
            }
        }
        self.items.retain(|k,(_,_,seen)|matches!(k,Item::Bits(_))||seen.saturating_add(2)>=self.last);
    }
    pub(super) fn submit(&mut self,d:&Desk){
        if self.wanted.is_empty()||self.job.is_some()||!self.error.is_empty()||d.editor.drawing()||d.paint.busy(){return;}
        let Ok(pool)=d.resources.queue()else{return;};
        let items=self.wanted.iter().copied().take(20).collect::<BTreeSet<_>>();
        let doc=d.editor.doc().clone();let color=d.selections.channels.colored;
        match pool.submit(Priority::Background,6*MIB,move|ctx|render(&doc,&items,color,ctx)){
            Ok(task)=>self.job=Some(task),
            Err(_)=>d.context.request_repaint_after(Duration::from_millis(120)),
        }
    }
    pub(super) fn button(&mut self,ui:&mut Ui,key:Item,side:f32,reserve:f32,name:&str,
        hint:&str,active:bool,tint:Option<C>,c:Chrome)->egui::Response{
        let (r,hit)=ui.allocate_exact_size(vec2((ui.available_width()-reserve).max(62.),side.max(37.)),Sense::click());
        if !ui.is_rect_visible(r){return hit;}
        if active||hit.hovered(){ui.painter().rect_filled(r,3.,if active{c.pink}else{c.hover});}
        let thumb=cell(r.left()+2.,r.center().y-16.5,48.,33.);
        ui.painter().rect(thumb,1.,C::from_rgb(23,23,27),Stroke::new(1.,if active{c.accent}else{c.edge}),StrokeKind::Inside);
        if self.items.get(&key).is_none_or(|(rev,_,_)|Some(*rev)!=self.key){self.wanted.insert(key);}
        if let Some((_,tex,seen))=self.items.get_mut(&key){
            *seen=self.last;
            let sz=tex.size_vec2();let k=(46./sz.x).min(31./sz.y);
            let inside=Rect::from_center_size(thumb.center(),sz*k);
            ui.painter().image(tex.id(),inside,Rect::from_min_max(Pos2::ZERO,pos2(1.,1.)),C::WHITE);
        }
        let mut x=thumb.right()+6.;
        if let Some(color)=tint{
            ui.painter().circle_filled(pos2(x+4.,r.center().y),3.8,color);
            x+=12.;
        }
        let suffix=if r.right()-x>81.&&!hint.is_empty(){50.}else{0.};
        label(ui,cell(x,r.top(),(r.right()-x-suffix).max(0.),r.height()),name,12.,if active{c.accent}else{c.text});
        if suffix>0.{end(ui,cell(r.right()-suffix-4.,r.top(),suffix,r.height()),hint,11.,c.sub);}
        hit
    }
    #[cfg(test)]
    pub(in crate::selection) fn ready(&self)->Result<bool,String>{
        if !self.error.is_empty(){return Err(self.error.clone());}
        Ok(self.job.is_none()&&!self.items.is_empty()&&self.wanted.is_empty())
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn one_merged_sample_drives_all_four_channels_and_raw_masks_obey_their_base(){
        let mut d=Document::new(2,1,Depth::Sixteen).unwrap();
        d.paper=Some([0,0,0,65535]);
        d.active_mut().pixels.row_mut(0,0,2)[0]=[65535,0,32768,32768];
        d.active_mut().mask=Some(Tiles::default());d.active_mut().mask_default=65535;
        let mut plane=Tiles::default();plane.row_mut(0,0,2)[1]=[0,0,0,12345];
        d.planes.insert("mds1.plane.3".into(),plane);
        let list=BTreeSet::from([Item::Bits(7),Item::Mask(d.active),Item::Extra(3)]);
        let images=render(&d,&list,false,&WorkContext::standalone()).unwrap().into_iter().collect::<BTreeMap<_,_>>();
        assert_eq!(images.len(),6);
        assert_eq!(images[&Item::Bits(7)].size,[94,47]);
        assert_eq!(images[&Item::Bits(7)].pixels[0],C::from_rgb(255,127,191));
        assert_eq!(images[&Item::Bits(7)].pixels[93],C::WHITE);
        assert_eq!(images[&Item::Bits(2)].pixels[0],C::from_gray(127));
        assert_eq!(images[&Item::Extra(3)].pixels[93],C::from_gray(48));
        assert_eq!(images[&Item::Mask(d.active)].pixels[0],C::WHITE);
        assert_eq!(components([21,53,15],true)[2],C::from_rgb(0,53,0));
    }
    #[test]
    fn sample_budget_and_coordinates_hold_for_thin_or_giant_documents(){
        for (w,h) in [(1,16384),(16384,1),(16384,16384),(1,1),(2791,543)]{
            let d=Document::new(w,h,Depth::Eight).unwrap();
            let [x,y]=size(&d);
            assert!((1..=94).contains(&x)&&(1..=64).contains(&y));
            assert!(source_coord(x-1,x,w)<w&&source_coord(y-1,y,h)<h);
        }
    }
}
