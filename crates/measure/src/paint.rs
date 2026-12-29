use super::*;
use mousedraw_paths::{Kind,Primitive,Paths,Work,project,put_layer_vector};

/// Read a clipped square without introducing paper into transparent pixels.
/// Weighted colors remain unassociated, with the area mean stored in alpha.
pub fn sample(d:&Document,spot:Spot,merged:bool,ctx:&Context)->Result<Color>{
    let p=spot.at;
    if !spot.valid()||p.x<0.||p.y<0.||p.x>=d.width as f64||p.y>=d.height as f64{return Err(BAD.into());}
    let x=p.x.floor()as u32;let y=p.y.floor()as u32;let r=spot.size/2;
    let x0=x.saturating_sub(r);let x1=(x+r+1).min(d.width);
    let y0=y.saturating_sub(r);let y1=(y+r+1).min(d.height);
    let n=(x1-x0)as usize;
    let mut out=[0u64;4];let mut buf=[[0;4];101];
    let source=&d.active_layer().pixels;
    for y in y0..y1{
        ctx.checkpoint()?;
        if merged{sample_span(d,x0,y,false,&mut buf[..n]);}
        else{
            let mut at=x0;
            while at<x1{
                let row=source.row(at,y,x1);let offset=(at-x0)as usize;
                buf[offset..offset+row.len()].copy_from_slice(row);at+=row.len()as u32;
            }
        }
        for &[r,g,b,a] in &buf[..n]{
            let alpha=a as u64;
            out[0]+=r as u64*alpha;out[1]+=g as u64*alpha;out[2]+=b as u64*alpha;out[3]+=alpha;
        }
    }
    let alpha=out[3];
    if alpha==0{return Ok([0;4]);}
    let area=n as u64*(y1-y0)as u64;
    Ok([((out[0]+alpha/2)/alpha)as u16,((out[1]+alpha/2)/alpha)as u16,
        ((out[2]+alpha/2)/alpha)as u16,((alpha+area/2)/area)as u16])
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Corner{TopLeft,TopRight,BottomLeft,BottomRight}
#[derive(Clone,Debug)]
pub struct Marker{
    pub length:f64,pub thickness:u32,pub corner:Corner,pub margin:u32,pub color:[u8;3],
    pub label:bool,pub below:bool,pub size:u32,
}
#[derive(Clone,Debug)]
pub struct Position{
    pub start:Point,pub end:Point,pub text:Option<(String,Point)>,
}
impl Marker{
    pub fn new(size:Coord,scale:&Scale)->Self{
        let shortest=size[0].min(size[1]);
        let font=(shortest/30).clamp(9,80);
        let desired=size[0]as f64*scale.ratio()*0.23;
        let base=10f64.powf(desired.log10().floor());
        let length=[1.,2.,5.,10.].into_iter().map(|m|m*base)
            .min_by(|x,y|(x-desired).abs().total_cmp(&(y-desired).abs())).unwrap_or(1.);
        Self{length,thickness:(font/4).max(1),corner:Corner::BottomLeft,margin:(shortest/28).min(128),color:[255;3],
            label:true,below:false,size:font}
    }
    pub fn position(&self,dimensions:Coord,scale:&Scale)->Result<Position>{
        let [w,h]=dimensions.map(f64::from);
        let margin=self.margin as f64;let width=self.length/scale.ratio();
        let text_h=if self.label{self.size as f64*1.5}else{0.};
        let height=self.thickness as f64;
        if !scale.valid()||!width.is_finite()||width<1.||width+2.*margin>w||
            height+text_h+2.*margin>h||height<1.||!(1..=4096).contains(&self.size){
            return Err("比例条超出可用区域，请调小长度、字号或边距".into());
        }
        let x=if matches!(self.corner,Corner::TopLeft|Corner::BottomLeft){margin}else{w-margin-width};
        let y=if matches!(self.corner,Corner::TopLeft|Corner::TopRight){margin}else{h-margin-height-text_h};
        let top=y+if self.below{0.}else{text_h};
        let caption=if self.below{y+height+self.size as f64*0.24}else{y};
        let text=self.label.then(||(format!("{} {}",number(self.length),scale.unit),Point::new(x+width*0.5,caption)));
        Ok(Position{start:Point::new(x,top),end:Point::new(x+width,top+height),text})
    }
}
pub fn scale_bar(d:&mut Document,scale:&Scale,marker:&Marker,budget:usize,ctx:&Context)->Result<u64>{
    ctx.checkpoint()?;
    let at=marker.position(d.dimensions(),scale)?;
    let mut curve=Primitive::new(Kind::Rect,at.start,at.end).build("scale-bar")?;
    curve.fill=hex(marker.color);
    let paths=Paths::single(curve);
    let mut next=d.clone();
    let mut layer=mousedraw_canvas::Layer::empty(d.next_id(),format!("比例条  {} {}",number(marker.length),scale.unit));
    put_layer_vector(&mut layer,Some(&paths))?;
    layer.pixels=project(&paths,d.dimensions(),Work::new(ctx,budget))?;
    let id=layer.id;
    next.layers.push(layer);
    next.active=id;next.edit_mask=false;
    next.validate()?;
    ctx.checkpoint()?;
    *d=next;
    Ok(id)
}
