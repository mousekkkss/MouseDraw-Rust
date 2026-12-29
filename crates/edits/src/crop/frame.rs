//! Apply a crop, optional perspective correction and output scaling in a
//! single mapping. Never round-trip low alpha through the screen texture.
use super::*;
use crate::{geometry::{self,Kernel},transform::{self as tx,Matrix,Quad,Field,rectangle,canvas}};

#[derive(Clone,Copy,Debug)]
pub struct Frame{
    pub source:Quad,
    pub output:Coord,
    pub dpi:f32,
    pub kernel:Kernel,
    pub retain:bool,
    pub extension:Option<Color>,
    pub flatten_text:bool,
}
impl Frame{
    pub fn apply(self,doc:&mut Document,w:&mut Work<'_>)->Result<()>{
        w.checkpoint()?;
        if self.output.iter().any(|&n|n==0||n>mousedraw_canvas::MAX_SIDE)
            || !self.dpi.is_finite() || !(1.0..=2400.0).contains(&self.dpi)||!tx::convex(self.source){
            return Err("请检查画布大小、裁剪角点和分辨率".into());
        }
        let mut next=doc.clone();
        let size=doc.dimensions();
        let original=rectangle(canvas(size));
        let goal=rectangle(canvas(self.output));
        let inv=Matrix::projection(goal,self.source)?;
        let [x,y]=self.source[0];
        let integer=x.fract()==0.&&y.fract()==0.&&goal.map(|p|tx::add(p,[x,y]))==self.source;
        let mut changed=false;
        if integer{
            if x!=0.||y!=0.||size!=self.output{
                reframe(&mut next,self.output,[-(x as i32),-(y as i32)],self.retain,w)?;
                changed=true;
            }
        }else{
            if !self.retain{forget(&mut next);}
            else{preserve_for_warp(&mut next,w)?;}
            if self.source==original{
                geometry::resize(&mut next,self.output,self.kernel,w)?;
            }else{
                let map=Field::projection(self.source,goal)?;
                if self.flatten_text && inv.0[6].abs().max(inv.0[7].abs())>1e-12{
                    for l in &mut next.layers{
                        if mousedraw_typography::is_text(l){mousedraw_typography::rasterize(l)?;}
                    }
                }
                tx::remap_document(&mut next,&map,self.output,self.kernel,w)?;
            }
            changed=true;
        }
        if let Some(fill)=self.extension.filter(|p|p[3]!=0){
            let [width,height]=size.map(f64::from);
            if self.source.iter().any(|&[x,y]|x<0.||y<0.||x>width||y>height){
                extend(&mut next,inv,[width,height],fill,w)?;
            }
        }
        if !changed&&next.dpi==self.dpi{return Err("调整后的尺寸与原图相同".into());}
        next.dpi=self.dpi;
        next.validate()?;
        w.checkpoint()?;
        *doc=next;
        Ok(())
    }
}
fn extend(d:&mut Document,back:Matrix,[width,height]:[f64;2],mut fill:Color,w:&mut Work<'_>)->Result<()>{
    if d.layers.len()>=MAX_LAYERS{return Err("无法增加扩展底色图层，请先合并图层或选透明背景".into());}
    if d.depth==Depth::Eight{fill=rgba16(rgba8(fill));}
    let mut l=Layer::empty(d.next_id(),"扩展底色");
    let outside=|[x,y]:[f64;2]|x<0.||y<0.||x>=width||y>=height;
    let mut solid=None;
    for ty in 0..d.height.div_ceil(EDGE){
        for tx in 0..d.width.div_ceil(EDGE){
            w.checkpoint()?;
            let key=[tx,ty];
            let [x,y]=key.map(|n|f64::from(n*EDGE));
            let [a,b]=d.tile_size(key);
            let corners=rectangle([x+0.5,y+0.5,x+f64::from(a)-0.5,y+f64::from(b)-0.5]).map(|p|back.map(p));
            if !corners.iter().any(|&p|outside(p)){continue;}
            let [left,top,right,bottom]=tx::bbox(corners);
            if a==EDGE&&b==EDGE&&(left>=width||right<0.||top>=height||bottom<0.){
                if solid.is_none(){
                    w.reserve(BYTES)?;
                    solid=Tile::from_pixels(vec![fill;PIXELS]).map(Arc::new);
                }
                w.reserve(128)?;
                l.pixels.set(key,solid.clone());
                continue;
            }
            w.reserve(BYTES)?;
            let mut pixels=vec![CLEAR;PIXELS];
            for j in 0..b{for i in 0..a{
                let p=back.map([x+f64::from(i)+0.5,y+f64::from(j)+0.5]);
                if outside(p){pixels[j as usize*SIDE+i as usize]=fill;}
            }}
            if pixels.iter().any(|p|*p!=CLEAR){l.pixels.set(key,Tile::from_pixels(pixels).map(Arc::new));}
        }
    }
    if l.pixels.iter().next().is_some(){d.layers.insert(0,l);}
    Ok(())
}

#[cfg(test)]
mod tests{
    use super::*;
    fn work(c:&Context)->Work<'_>{Work::new(c,96<<20)}
    fn default_frame(size:Coord)->Frame{
        Frame{source:rectangle(canvas(size)),output:size,kernel:Kernel::Cubic,dpi:300.,retain:true,extension:None,flatten_text:false}
    }
    #[test]
    fn translate_and_extend_uses_a_separate_paintable_bottom_layer(){
        let mut d=Document::new(130,7,Depth::Sixteen).unwrap();
        let p=[50003,8,225,1071];let fill=[12345,231,999,65535];
        d.active_mut().pixels.row_mut(129,0,130)[0]=p;
        let id=d.active;
        let c=Context::standalone();
        let design=Frame{source:rectangle([-151.,-132.,133.,24.]),output:[284,156],extension:Some(fill),dpi:600.,..default_frame(d.dimensions())};
        design.apply(&mut d,&mut work(&c)).unwrap();
        assert_eq!(d.active,id);assert_eq!(d.dpi,600.);
        assert_eq!(d.active_layer().pixels.pixel(280,132),p);
        assert_eq!(d.layers.len(),2);
        for (x,y) in [(0,0),(128,131),(150,134),(281,137),(277,139),(283,155)]{assert_eq!(d.layers[0].pixels.pixel(x,y),fill);}
        for (x,y) in [(151,132),(280,132),(151,138),(280,138)]{assert_eq!(d.layers[0].pixels.pixel(x,y),CLEAR);}
        assert!(!can_restore(&d));
    }
    #[test]
    fn projective_crop_preserves_an_editable_original_and_commit_is_atomic(){
        let mut d=Document::new(190,133,Depth::Sixteen).unwrap();
        let c=Context::standalone();
        let p=[1,65532,12345,48736];
        for y in 0..133{for x in [0,128]{d.active_mut().pixels.row_mut(x,y,190).fill(p);}}
        let design=Frame{source:[[12.,13.],[170.,3.],[177.,111.],[4.,123.]],output:[115,108],..default_frame(d.dimensions())};
        assert!(design.apply(&mut d,&mut Work::new(&c,1)).is_err());
        assert_eq!(d.dimensions(),[190,133]);assert!(!can_restore(&d));
        design.apply(&mut d,&mut work(&c)).unwrap();
        assert!(can_restore(&d)&&!can_reveal(&d));
        assert_eq!(d.dimensions(),[115,108]);
        assert_eq!(d.active_layer().pixels.pixel(11,53),p);
        restore(&mut d,&mut work(&c)).unwrap();
        assert_eq!(d.dimensions(),[190,133]);
        assert_eq!(d.active_layer().pixels.pixel(188,132),p);
    }
    #[test]
    fn dpi_only_and_uniform_resample_do_not_erase_the_existing_selection(){
        let c=Context::standalone();
        let mut d=Document::new(128,128,Depth::Eight).unwrap();
        d.selection=Some(Selection::rectangle([128,128],[10,11],[40,42]));
        Frame{dpi:450.,..default_frame([128,128])}.apply(&mut d,&mut work(&c)).unwrap();
        assert_eq!(d.dpi,450.);assert!(!can_restore(&d));
        Frame{output:[256,256],kernel:Kernel::Nearest,..default_frame([128,128])}.apply(&mut d,&mut work(&c)).unwrap();
        assert_eq!(d.selection.as_ref().unwrap().bounds(),Some([20,22,80,84]));
        assert!(can_restore(&d));
    }
}
