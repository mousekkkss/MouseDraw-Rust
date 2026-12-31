//! Source readers split masks at the point where the effect stack expects
//! them. A hidden-mask flag clips the entire finished style, otherwise the
//! same mask defines the silhouette from which the style is generated.
use super::*;
pub(super) struct Local{pub colors:Vec<Color>,pub lost:Vec<u16>}
pub(super) struct Reader<'a>{
    doc:&'a Document,
    layer:&'a Layer,
    raster:Option<&'a Tiles>,
    vector:Option<(&'a Tiles,u16)>,
    before:[bool;2],
    pub group:Option<&'a dyn Fn(Coord)->Arc<Local>>,
    pub bounds_hint:Option<&'a dyn Fn()->Rect>,
}
pub(super) struct Mask<'a>{
    row:Option<usize>, weights:[u16;SIDE],
    layer:&'a Layer,raster:Option<Option<Arc<crate::Tile>>>,vector:Option<(Option<&'a crate::Tile>,u16)>,
}
impl Mask<'_>{
    // A masked adjustment can visit the same row multiple times. Unpack
    // alpha once, without ever creating a permanent RGBA16 mask copy.
    pub fn at(&mut self,i:usize)->u16{
        if self.empty(){return u16::MAX;}
        let y=i/SIDE;
        if self.row!=Some(y){
            if let Some(raw)=&self.raster{
                if let Some(page)=raw{
                    page.copy_alpha_span(y*SIDE,&mut self.weights);
                    for v in &mut self.weights{*v=self.layer.mask_strength(*v);}
                }else{self.weights.fill(self.layer.mask_strength(self.layer.mask_default));}
            }else{self.weights.fill(u16::MAX);}
            if let Some((vector,base))=self.vector{
                let mut alpha=[base;SIDE];
                if let Some(page)=vector{page.copy_alpha_span(y*SIDE,&mut alpha);}
                for (v,&a) in self.weights.iter_mut().zip(&alpha){*v=mul(*v,a);}
            }
            self.row=Some(y);
        }
        self.weights[i%SIDE]
    }
    pub fn empty(&self)->bool{self.raster.is_none()&&self.vector.is_none()}
}
impl<'a> Reader<'a>{
    pub fn new(doc:&'a Document,layer:&'a Layer,program:Option<&Program>)->Self{
        let before=program.map_or([false;2],|p|{
            let s=p.style();
            if s.transparency_shapes&&s.items.iter().any(mousedraw_style::Step::active){[!s.mask_hides_effects,!s.vector_hides_effects]}
            else{[false;2]}
        });
        let raster=layer.mask.as_ref().filter(|_|layer.mask_enabled&&layer.mask_density!=0);
        Self{doc,layer,raster,vector:crate::vector_mask::for_layer(doc,layer),before,group:None,bounds_hint:None}
    }
    pub fn mask(&self,key:Coord,before:bool)->Mask<'_>{
        let raster=self.raster.filter(|_|self.before[0]==before).map(|_|self.layer.mask_tile(self.doc.dimensions(),key));
        let vector=self.vector.filter(|_|self.before[1]==before).map(|(m,b)|(m.tile(key).map(Arc::as_ref),b));
        Mask{layer:self.layer,raster,vector,row:None,weights:[0;SIDE]}
    }
    pub fn empty_near(&self,r:Rect,pad:u32)->bool{
        if self.group.is_some(){return false}
        let lo=tiles::coord(r.x.saturating_sub(pad),r.y.saturating_sub(pad));
        let hi=tiles::coord(r.x+r.width-1+pad,r.y+r.height-1+pad);
        self.layer.pixels.window(lo,hi).next().is_none()
    }
    fn measure(&self)->Rect{
        if let Some(group)=self.bounds_hint{return group()}
        let mut left=self.doc.width;let mut top=self.doc.height;
        let mut right=0;let mut bottom=0;
        for (key,t)in self.layer.pixels.iter(){
            let x=key[0]*EDGE;let y=key[1]*EDGE;
            let [w,h]=self.doc.tile_size(key);
            if w==0||h==0||left<=x&&top<=y&&right>=x+w&&bottom>=y+h{continue}
            let mut mask=self.mask(key,true);
            for j in 0..h{
                let start=j as usize*SIDE;
                let mut scratch=[CLEAR;SIDE];
                let row=t.scan(start,&mut scratch[..w as usize]);
                let mut occupied=|(k,p):(usize,&Color)|p[3]>0&&(mask.empty()||mul(p[3],mask.at(start+k))!=0);
                let Some(first)=row.iter().enumerate().position(&mut occupied)else{continue};
                let last=row.iter().enumerate().rposition(occupied).unwrap();
                left=left.min(x+first as u32);right=right.max(x+last as u32+1);
                top=top.min(y+j);bottom=bottom.max(y+j+1);
            }
        }
        Rect::new(left,top,right.saturating_sub(left),bottom.saturating_sub(top))
    }
}
impl Pixels for Reader<'_>{
    fn size(&self)->[u32;2]{self.doc.dimensions()}
    fn bounds(&self)->Rect{cache::frame(self.layer.id,||self.measure())}
    fn read(&self,mut x:u32,y:u32,mut out:&mut[Color]){
        while !out.is_empty(){
            let n=out.len().min(tiles::span(x,self.doc.width));
            if n==0||y>=self.doc.height{out.fill(CLEAR);return}
            let (head,tail)=out.split_at_mut(n);
            let key=tiles::coord(x,y);let offset=tiles::offset(x,y);
            if let Some(read)=self.group{
                let input=read(key);head.copy_from_slice(&input.colors[offset..offset+n]);
            }else{self.layer.pixels.copy_row_into(x,y,head);}
            let mut mask=self.mask(key,true);
            if !mask.empty(){
                for (i,p)in head.iter_mut().enumerate(){p[3]=mul(p[3],mask.at(offset+i));}
            }
            x+=n as u32;out=tail;
        }
    }
}
