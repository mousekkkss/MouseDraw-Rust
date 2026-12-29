use super::*;
use mousedraw_selection::lab;
use mousedraw_canvas::{Coord,EDGE,Color,rgba8,blend};
use egui::ColorImage;
use mask::Reader;
#[derive(Clone,Copy,PartialEq,Eq,Default)]
pub(super) enum ViewMode{#[default] Overlay,Bw,Dark,Light,Transparent,Edges,Original}
impl ViewMode{
    pub fn title(self)->&'static str{
        match self{Self::Overlay=>"叠加",Self::Bw=>"黑白",Self::Dark=>"黑底",Self::Light=>"白底",Self::Transparent=>"透明",Self::Edges=>"边缘",Self::Original=>"原图"}
    }
}
pub(super) struct Picture{
    pub image:ColorImage,pub colors:Vec<Color>,pub scale:u32,pub area:f32,pub count:Option<usize>,
}
pub(super) struct Displayed{
    pub texture:egui::TextureHandle,pub colors:Vec<Color>,pub scale:u32,pub area:f32,pub count:Option<usize>,
}
impl Displayed{
    pub fn sample(&self,p:Point)->Color{
        let [w,h]=self.texture.size();
        let x=((p[0]/self.scale as f32) as usize).min(w-1);
        let y=((p[1]/self.scale as f32) as usize).min(h-1);
        self.colors[y*w+x]
    }
}
fn projection(reader:Reader<'_>,size:Coord,scale:u32,w:Work<'_>)->Result<Vec<Color>,String>{
    let count=size[0] as usize*size[1] as usize;
    w.reserve(count*8+tiles::BYTES)?;
    let mut pixels=vec![reader.base();count];
    if scale<=5{
        for key in reader.keys(w)?{
            w.check()?;
            let local=reader.tile(key);
            let [width,height]=reader.size();
            let x0=key[0]*EDGE;let y0=key[1]*EDGE;
            for y in y0..(y0+EDGE).min(height){
                if (y/scale*scale+scale/2).min(height-1)!=y{continue;}
                for x in x0..(x0+EDGE).min(width){
                    if (x/scale*scale+scale/2).min(width-1)!=x{continue;}
                    let i=(y/scale*size[0]+x/scale) as usize;
                    pixels[i]=local[tiles::offset(x,y)];
                }
            }
        }
    }else{
        let [width,height]=reader.size();
        for y in 0..size[1]{
            w.check()?;
            for x in 0..size[0]{
                pixels[(y*size[0]+x) as usize]=reader.sample([
                    (x*scale+scale/2).min(width-1),(y*scale+scale/2).min(height-1)
                ]);
            }
        }
    }
    Ok(pixels)
}
fn scalar(src:Reader<'_>,input:Input,size:Coord,scale:u32,w:Work<'_>)->Result<Selection,String>{
    let values=projection(src,size,scale,w)?;
    let mut m=Selection::new(size,0);
    for (y,row) in values.chunks_exact(size[0] as usize).enumerate(){
        if y%32==0{w.check()?;}
        for (x,&v) in row.iter().enumerate(){
            let a=if src.monochrome(){v[3]}else{input.component.covered(v)};
            let a=if input.invert{!a}else{a};
            if a!=0{m.row_mut(x as u32,y as u32)[0]=a;}
        }
    }
    Ok(m)
}
pub(super) fn render(d:&Document,mut o:Analysis,view:ViewMode,opacity:f32,side:u32,w:Work<'_>)->Result<Picture,String>{
    let scale=d.width.max(d.height).div_ceil(side.max(128));
    let size=d.dimensions().map(|v|v.div_ceil(scale));
    let mut thumb=Document::new(size[0],size[1],Depth::Sixteen)?;
    thumb.paper=None;
    let colors=projection(Reader::new(d,o.source)?,size,scale,w)?;
    let [width,height]=size;
    for y in 0..height{
        let mut x=0;
        while x<width{
            let start=(y*width+x) as usize;
            let target=thumb.active_mut().pixels.row_mut(x,y,width);
            target.copy_from_slice(&colors[start..start+target.len()]);
            x+=target.len() as u32;
        }
    }
    if d.selection.is_some(){
        let input=Input::new(Source::Selection,Component::Alpha);
        thumb.selection=Some(scalar(Reader::new(d,input.source)?,input,size,scale,w)?);
    }
    if let Some(input)=o.origin.filter(|_|o.kind==Kind::Refine){
        let origin=scalar(Reader::new(d,input.source)?,input,size,scale,w)?;
        origin.install_mask(thumb.active_mut());
        o.origin=Some(Input::new(Source::Mask(thumb.active),Component::Alpha));
    }
    o.source=Source::Layer(thumb.active);
    let ratio=scale as f32;
    for v in [&mut o.feather,&mut o.radius,&mut o.smooth,&mut o.shift,&mut o.gap]{*v/=ratio;}
    for sample in &mut o.samples{sample.point=sample.point.map(|n|n/ratio);}
    for mark in &mut o.strokes{
        mark.diameter=(mark.diameter/ratio).max(0.1);
        for p in &mut mark.points{*p=p.map(|n|n/ratio);}
    }
    let mut mask=lab::analyze(&thumb,&o,w)?;
    let mut count=None;
    if o.kind==Kind::Objects{
        let mut selected=Selection::new(size,0);
        let min=o.minimum.div_ceil(u64::from(scale)*u64::from(scale));
        let items=mask::objects(&mask,min,o.cutoff,o.diagonal,o.largest,w)?;
        count=Some(items.len());
        for item in items{selected=mask::combine(Some(&selected),&item.mask,Mode::Add,w)?;}
        mask=selected;
    }
    let mut total=0u64;
    let mut image=ColorImage::new([width as usize,height as usize],C::TRANSPARENT);
    let foreground=if o.cleanup>0.&&matches!(view,ViewMode::Transparent|ViewMode::Dark|ViewMode::Light){
        Some(lab::cutout(&thumb,&o,&mask,true,w)?)
    }else{None};
    for y in 0..height{
        if y%32==0{w.check()?;}
        for x in 0..width{
            let k=(y*width+x) as usize;
            let c=colors[k];let a=mask.value(x,y);total+=u64::from(a);
            let grey=|v:u16|[v,v,v,65535];
            let mut cut=foreground.as_ref().map_or(c,|t|t.pixel(x,y));
            if foreground.is_none(){cut[3]=mousedraw_canvas::mul(c[3],a);}
            let bg=match view{
                ViewMode::Dark=>grey(0),ViewMode::Light=>grey(65535),
                _=>grey(if ((x/9)+(y/9))%2==0{33500}else{42500}),
            };
            let p=match view{
                ViewMode::Overlay=>blend(blend(bg,c,65535,Blend::Normal),[63221,6419,15420,!a],(opacity*65535.) as u16,Blend::Normal),
                ViewMode::Original=>blend(bg,c,65535,Blend::Normal),
                ViewMode::Bw=>grey(a),
                ViewMode::Edges=>{
                    let b=mask.value(x+1,y);let u=mask.value(x,y+1);
                    if a.abs_diff(b).max(a.abs_diff(u))>4096{[65535,53880,9200,65535]}else{blend(grey(9030),c,19000,Blend::Normal)}
                }
                _=>blend(bg,cut,65535,Blend::Normal),
            };
            let [r,g,b,_]=rgba8(p);image.pixels[k]=C::from_rgb(r,g,b);
        }
    }
    Ok(Picture{image,colors,scale,area:total as f32/(width*height) as f32/65535.,count})
}
