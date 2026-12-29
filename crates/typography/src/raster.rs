//! Divide outlines by the sparse 128 px page grid. A single pair of masks is
//! reused for all pages, even when the transformed ink spans a very large sheet.
use super::*;
use fonts::Book;
use layout::Placed;
use std::{collections::BTreeMap,sync::Arc};
use mousedraw_canvas::{self as canvas,Color,EDGE,SIDE,PIXELS,Blend,Tile};
use tiny_skia as sk;

#[derive(Debug,Clone,Copy,PartialEq)]
pub struct Viewport{
    pub size:Coord,
    pub depth:Depth,
    /// Document coordinate of the top-left corner of the preview.
    pub origin:Point,
    pub scale:f32,
}
impl Viewport{
    pub fn full(size:Coord,depth:Depth)->Self{Self{size,depth,origin:Point::ZERO,scale:1.}}
    fn valid(self)->bool{
        self.size.iter().all(|n|(1..=canvas::MAX_SIDE).contains(n))&&self.scale.is_finite()&&self.scale>0.&&self.scale<=256.
            &&self.origin.x.is_finite()&&self.origin.y.is_finite()
    }
}
#[derive(Debug,Clone,Default)]
pub struct Metrics{
    /// Local text rectangle [left,top,width,height] before the layer matrix.
    pub frame:[f32;4],
    /// Local line segments before the layer affine, empty for curved text.
    pub baselines:Vec<[[f32;2];2]>,
    /// Unclipped ink bounds [left,top,width,height] in document coordinates.
    pub ink:Option<[f32;4]>,
    pub rows:usize,
    pub overflow:bool,
    pub missing:u32,
    pub guide:Vec<Point>,
    pub start:Option<Point>,
}
pub struct Rendering{pub pixels:Tiles,pub metrics:Metrics}
#[derive(Clone,Copy)]
struct Mapper<'a>{t:&'a Spec,frame:[f32;4],view:Viewport}
impl Mapper<'_>{
    fn map(self,point:Point)->Point{
        // Stroke expansion, join selection and warp subdivision must all use
        // identical coordinates for a full document and any cropped viewport.
        // Apply the camera translation only in the final page transform.
        self.t.world(self.t.warp.map(point,self.frame))*self.view.scale
    }
    fn offset(self)->Point{
        self.view.origin*self.view.scale
    }
}

struct Contour<'a>{
    map:Mapper<'a>,
    path:sk::PathBuilder,
    first:Point,
    prev:Point,
    count:usize,
    limit:usize,
    failed:bool,
}
impl<'a> Contour<'a>{
    fn new(map:Mapper<'a>,free:usize)->Self{
        Self{map,path:sk::PathBuilder::new(),first:Point::ZERO,prev:Point::ZERO,
            count:0,limit:(free/40).min(131072),failed:false}
    }
    fn start(&mut self,p:Point){
        if self.failed{return;}
        self.first=p;self.prev=p;
        let q=self.map.map(p);self.path.move_to(q.x,q.y);
        self.charge(1);
    }
    fn charge(&mut self,n:usize){self.count+=n;self.failed|=self.count>self.limit;}
    /// Flatness is measured in output pixels. Re-test at quarter points so S
    /// curves cannot be mistaken for straight segments at their midpoint.
    fn subdivide(&mut self,[a,b,c,d]:[Point;4],depth:u8){
        if self.failed{return;}
        let e=(a+b)*0.5;let f=(b+c)*0.5;let g=(c+d)*0.5;
        let h=(e+f)*0.5;let i=(f+g)*0.5;let m=(h+i)*0.5;
        let p=self.map.map(a);let q=self.map.map(d);
        let flat=|(z,v):(Point,f32)|(self.map.map(z)-(p+(q-p)*v)).length()<=0.12;
        let left=(a+e*3.+h*3.+m)*0.125;
        let right=(m+i*3.+g*3.+d)*0.125;
        if depth==11||flat((m,0.5))&&flat((left,0.25))&&flat((right,0.75)){
            self.path.line_to(q.x,q.y);self.charge(1);
        }else{
            self.subdivide([a,e,h,m],depth+1);
            self.subdivide([m,i,g,d],depth+1);
        }
    }
    fn line(&mut self,p:Point){
        if self.failed{return;}
        if self.map.t.warp.active(){
            let u=(p-self.prev)*(1./3.);
            self.subdivide([self.prev,self.prev+u,p-u,p],0);
        }else{
            let q=self.map.map(p);self.path.line_to(q.x,q.y);self.charge(1);
        }
        self.prev=p;
    }
    fn quad(&mut self,b:Point,c:Point){
        if self.failed{return;}
        if self.map.t.warp.active(){
            self.subdivide([self.prev,(self.prev+b*2.)*(1./3.),(c+b*2.)*(1./3.),c],0);
        }else{
            let q=self.map.map(b);let p=self.map.map(c);
            self.path.quad_to(q.x,q.y,p.x,p.y);self.charge(2);
        }
        self.prev=c;
    }
    fn cubic(&mut self,b:Point,c:Point,d:Point){
        if self.failed{return;}
        if self.map.t.warp.active(){
            self.subdivide([self.prev,b,c,d],0);
        }else{
            let q=self.map.map(b);let r=self.map.map(c);let p=self.map.map(d);
            self.path.cubic_to(q.x,q.y,r.x,r.y,p.x,p.y);self.charge(3);
        }
        self.prev=d;
    }
    fn close(&mut self){
        if self.failed{return;}
        if self.prev!=self.first{self.line(self.first);}
        self.path.close();
    }
    fn rectangle(&mut self,rect:[Point;4]){
        self.start(rect[0]);for p in &rect[1..]{self.line(*p);}self.close();
    }
    fn finish(self,budget:&mut Budget<'_>)->Result<Option<sk::Path>>{
        if self.failed{return Err(LIMIT.into());}
        budget.allocate(self.count*40)?;
        Ok(self.path.finish())
    }
}
struct Glyph<'a,'b>{
    contour:&'a mut Contour<'b>,item:&'a Placed,offset:Point,italic:bool,
}
impl Glyph<'_,'_>{
    fn local(&self,x:f32,y:f32)->Point{
        let cell=&self.item.cell;
        let y=(self.offset.y-y)*cell.sy;
        self.item.position((self.offset.x+x)*cell.sx-if self.italic{0.205*y}else{0.},y)
    }
}
impl ttf_parser::OutlineBuilder for Glyph<'_,'_>{
    fn move_to(&mut self,x:f32,y:f32){self.contour.start(self.local(x,y));}
    fn line_to(&mut self,x:f32,y:f32){self.contour.line(self.local(x,y));}
    fn quad_to(&mut self,x:f32,y:f32,u:f32,v:f32){self.contour.quad(self.local(x,y),self.local(u,v));}
    fn curve_to(&mut self,x:f32,y:f32,u:f32,v:f32,a:f32,b:f32){self.contour.cubic(self.local(x,y),self.local(u,v),self.local(a,b));}
    fn close(&mut self){self.contour.close();}
}
#[derive(Clone,Copy,PartialEq)]
struct Tint{fill:[u8;3],line:[u8;3],opacity:u16}
struct Mark{path:sk::Path,weight:f32,stroke:f32,tint:Tint}
struct Grid<'a>{
    marks:Vec<Mark>,
    pages:BTreeMap<Coord,Vec<usize>>,
    map:Mapper<'a>,
    bounds:Option<[f32;4]>,
}
impl Grid<'_>{
    fn add(&mut self,mark:Mark,budget:&mut Budget<'_>)->Result<()>{
        let b=mark.path.bounds();
        let pad=(mark.stroke+mark.weight)*0.5+1.;
        let [x,y,r,s]=[b.left()-pad,b.top()-pad,b.right()+pad,b.bottom()+pad];
        if ![x,y,r,s].iter().all(|a|a.is_finite()){return Err(INVALID.into());}
        let mut ext=self.bounds.unwrap_or([x,y,r,s]);
        ext=[ext[0].min(x),ext[1].min(y),ext[2].max(r),ext[3].max(s)];
        self.bounds=Some(ext);
        let origin=self.map.offset();
        let (x,y,r,s)=(x-origin.x,y-origin.y,r-origin.x,s-origin.y);
        let [w,h]=self.map.view.size;
        if x>=w as f32||y>=h as f32||r<=0.||s<=0.{return Ok(());}
        if (r-x).max(s-y)>1048576.{return Err(LIMIT.into());}
        let x0=x.max(0.) as u32/EDGE;
        let y0=y.max(0.) as u32/EDGE;
        let x1=(r.ceil() as u32).min(w).div_ceil(EDGE);
        let y1=(s.ceil() as u32).min(h).div_ceil(EDGE);
        budget.allocate(160+((x1-x0)*(y1-y0)) as usize*32)?;
        budget.checkpoint((x1-x0) as u64*(y1-y0) as u64*(PIXELS/2) as u64)?;
        for cy in y0..y1{
            for cx in x0..x1{
                let entry=self.pages.entry([cx,cy]).or_default();
                if entry.is_empty(){budget.allocate(160)?;}
                entry.push(self.marks.len());
            }
        }
        self.marks.push(mark);
        Ok(())
    }
    fn cell(&mut self,item:&Placed,book:&Book<'_>,budget:&mut Budget<'_>)->Result<()>{
        let c=&item.cell;
        let style=&c.style;
        let face=&book.faces[c.face];
        let [a,b,u,v]=self.map.t.matrix;
        let scale=(a*v-b*u).abs().sqrt()*self.map.view.scale;
        let weight=if style.weight&&!face.is_bold(){(c.size*0.06).max(0.5)*scale}else{0.};
        let stroke=style.stroke*2.*scale*(style.stretch_x*style.stretch_y).sqrt();
        let tint=Tint{fill:rgb(&style.color).ok_or(INVALID)?,line:rgb(&style.outline).ok_or(INVALID)?,
            opacity:(style.opacity*65535.).round() as u16};
        let mut shape=Contour::new(self.map,budget.free);
        for g in &c.glyphs{
            let mut glyph=Glyph{contour:&mut shape,item,offset:Point::new(g.x,g.y),italic:style.italic&&!face.is_italic()};
            let _=face.outline_glyph(ttf_parser::GlyphId(g.glyph),&mut glyph);
            if shape.failed{return Err(LIMIT.into());}
        }
        if let Some(path)=shape.finish(budget)?{self.add(Mark{path,weight,stroke,tint},budget)?;}
        for bar in &item.bars{
            let mut decor=Contour::new(self.map,budget.free);
            decor.rectangle(*bar);
            if let Some(path)=decor.finish(budget)?{self.add(Mark{path,weight:0.,stroke:0.,tint},budget)?;}
        }
        Ok(())
    }
    fn ink(&self)->Option<[f32;4]>{
        let view=self.map.view;
        self.bounds.map(|[a,b,c,d]|[a/view.scale,b/view.scale,(c-a)/view.scale,(d-b)/view.scale])
    }
    fn clipping(&self,budget:&mut Budget<'_>)->Result<Option<sk::Path>>{
        let t=self.map.t;
        if !t.clip_box||t.path.is_some()||t.box_width==0.&&t.box_height==0.{return Ok(None);}
        let [x,y,w,h]=self.map.frame;
        let mut shape=Contour::new(self.map,budget.free);
        shape.rectangle([Point::new(x,y),Point::new(x+w,y),Point::new(x+w,y+h),Point::new(x,y+h)]);
        shape.finish(budget)
    }
    fn paint(&self,budget:&mut Budget<'_>)->Result<Tiles>{
        let view=self.map.view;
        let factor=if view.depth==Depth::Sixteen{2usize}else{1};
        let side=(SIDE*factor) as u32;
        let mut buffer=sk::Pixmap::new(side,side).ok_or(LIMIT)?;
        let clip=self.clipping(budget)?;
        let mut fill=sk::Paint::default();
        fill.anti_alias=true;fill.set_color_rgba8(255,0,0,255);
        let mut line=sk::Paint::default();
        line.anti_alias=true;line.set_color_rgba8(0,0,255,255);
        let mut target=Tiles::default();
        let mut group=vec![[0u16;4];PIXELS];
        for (&[cx,cy],indices) in &self.pages{
            budget.checkpoint(PIXELS as u64)?;
            let x=cx*EDGE;let y=cy*EDGE;
            let w=EDGE.min(view.size[0]-x) as usize;
            let h=EDGE.min(view.size[1]-y) as usize;
            let n=factor as f32;
            let origin=self.map.offset();
            let transform=sk::Transform::from_row(n,0.,0.,n,-(origin.x+x as f32)*n,-(origin.y+y as f32)*n);
            let mask=if let Some(frame)=&clip{
                let mut mask=sk::Mask::new(side,side).ok_or(LIMIT)?;
                mask.fill_path(frame,sk::FillRule::Winding,true,transform);
                Some(mask)
            }else{None};
            let mut page=vec![[0u16;4];PIXELS];
            let mut at=0;
            while at<indices.len(){
                let opacity=self.marks[indices[at]].tint.opacity;
                group.fill([0;4]);
                while at<indices.len()&&self.marks[indices[at]].tint.opacity==opacity{
                    let tint=self.marks[indices[at]].tint;
                    let start=at;
                    while at<indices.len()&&self.marks[indices[at]].tint==tint{at+=1;}
                    if opacity==0{continue;}
                    budget.checkpoint((PIXELS*factor*factor) as u64)?;
                    buffer.fill(sk::Color::TRANSPARENT);
                    let marks=&indices[start..at];
                    for border in [true,false]{
                        for &id in marks{
                            let mark=&self.marks[id];
                            if border&&mark.stroke==0.{continue;}
                            let width=mark.weight+if border{mark.stroke}else{0.};
                            let paint=if border{&line}else{&fill};
                            if width>0.{
                                let stroke=sk::Stroke{width,line_join:sk::LineJoin::Round,line_cap:sk::LineCap::Round,..Default::default()};
                                buffer.stroke_path(&mark.path,paint,&stroke,transform,None);
                            }
                            if !border{buffer.fill_path(&mark.path,paint,sk::FillRule::Winding,transform,None);}
                        }
                    }
                    colorize(&buffer,mask.as_ref(),&mut group,tint,factor,w,h);
                }
                if opacity>0{
                    for (dst,&src) in page.iter_mut().zip(&group){
                        if src[3]!=0{*dst=canvas::blend(*dst,src,opacity,Blend::Normal);}
                    }
                }
            }
            if view.depth==Depth::Eight{for p in &mut page{*p=canvas::rgba16(canvas::rgba8(*p));}}
            if page.iter().any(|p|p[3]!=0){
                budget.allocate(canvas::tiles::BYTES+512)?;
                target.set([cx,cy],Some(Arc::new(Tile::from_pixels(page).ok_or(LIMIT)?)));
            }
        }
        Ok(target)
    }
}
/// Red and blue encode the fill and remaining outline coverage. Apply the
/// shared run opacity only after all glyphs, strokes and decorations overlap.
fn colorize(buf:&sk::Pixmap,mask:Option<&sk::Mask>,dst:&mut [Color],tint:Tint,n:usize,w:usize,h:usize){
    let pixels=buf.data();
    let max=65025*(n*n) as u32;
    for y in 0..h{
        for x in 0..w{
            let (mut fill,mut edge,mut alpha)=(0u32,0u32,0u32);
            for dy in 0..n{
                let first=(y*n+dy)*SIDE*n+x*n;
                for i in first..first+n{
                    let clip=mask.map_or(255,|m|u32::from(m.data()[i]));
                    fill+=pixels[4*i] as u32*clip;
                    edge+=pixels[4*i+2] as u32*clip;
                    alpha+=pixels[4*i+3] as u32*clip;
                }
            }
            let total=fill+edge;
            if total==0||alpha==0{continue;}
            let mut src=[0u16;4];
            for (k,v) in src.iter_mut().take(3).enumerate(){
                let sum=tint.fill[k] as u64*fill as u64+tint.line[k] as u64*edge as u64;
                *v=((sum*257+u64::from(total)/2)/u64::from(total)) as u16;
            }
            src[3]=((u64::from(alpha)*65535+u64::from(max)/2)/u64::from(max)) as u16;
            let i=y*SIDE+x;
            dst[i]=canvas::blend(dst[i],src,65535,Blend::Normal);
        }
    }
}
pub fn render(spec:&Spec,fonts:&[Face<'_>],view:Viewport,bytes:usize,ctx:&Context)->Result<Rendering>{
    spec.validate()?;
    if !view.valid(){return Err(INVALID.into());}
    let mut budget=Budget::new(bytes,ctx)?;
    let book=Book::new(fonts)?;
    let layout=layout::build(spec,&book,&mut budget)?;
    let map=Mapper{t:spec,frame:layout.frame,view};
    let mut grid=Grid{marks:vec![],pages:BTreeMap::new(),map,bounds:None};
    for cell in &layout.cells{
        budget.checkpoint(64)?;
        grid.cell(cell,&book,&mut budget)?;
    }
    let metrics=Metrics{
        baselines:layout.baselines,
        frame:layout.frame,rows:layout.rows,overflow:layout.overflow,missing:layout.missing,
        guide:layout.route.as_ref().map(Route::guide).unwrap_or_default(),
        start:layout.route.as_ref().map(|p|p.point(0.).0),
        ink:grid.ink(),
    };
    let pixels=grid.paint(&mut budget)?;
    ctx.checkpoint()?;
    Ok(Rendering{pixels,metrics})
}
