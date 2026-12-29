//! Geometric masks are independent of the backdrop. A prepared block may
//! be reused for point samples, a row, or several different blend settings.
use super::*;
use crate::{field::Field,curve::Curve,pigment::{Pigment,mix,noise}};
#[path="lighting.rs"]mod lighting;

#[derive(Clone,Copy,Default,Debug,PartialEq,Eq)]
pub struct Rect{pub x:u32,pub y:u32,pub width:u32,pub height:u32}
impl Rect{
    pub fn new(x:u32,y:u32,width:u32,height:u32)->Self{Self{x,y,width,height}}
    pub fn len(&self)->usize{(self.width as usize).saturating_mul(self.height as usize)}
    pub fn is_empty(&self)->bool{self.width==0||self.height==0}
    pub fn contains(&self,x:u32,y:u32)->bool{x>=self.x&&y>=self.y&&x-self.x<self.width&&y-self.y<self.height}
}
/// read() is called only for valid spans inside the canvas.
pub trait Pixels{
    fn size(&self)->[u32;2];
    fn read(&self,x:u32,y:u32,out:&mut[Color]);
    fn bounds(&self)->Rect{let [w,h]=self.size();Rect::new(0,0,w,h)}
}
struct Pass{
    p:Step,paint:Pigment,level:Curve,shape:Curve,
    angle:f64,altitude:f64,frame:bool,
}
#[derive(Clone,Copy,Default)]
struct BandSize{inner:f64,outer:f64}
fn sizes(p:&Step)->BandSize{
    match p.side{
        Side::Outside=>BandSize{outer:p.size,inner:0.},Side::Inside=>BandSize{inner:p.size,outer:0.},
        Side::Center=>BandSize{inner:p.size/2.,outer:p.size/2.},
    }
}
/// Compiled once per distinct descriptor. The unscaled descriptor remains
/// available for editing and lossless round-trips.
pub struct Program{
    style:Style,passes:Vec<Pass>,band:BandSize,edge:usize,padding:u32,extension:u32,
    uses_frame:bool,gate:bool,
}
impl Program{
    pub fn new(style:Style)->Result<Self,String>{
        style.validate()?;
        let mut passes=vec![];
        let mut band=BandSize::default();
        let mut edge=0.;let mut padding=0.;let mut extension=0.;let mut uses_frame=false;
        if style.enabled{for item in style.items.iter().rev().filter(|p|p.active()){
            let mut p=item.clone();
            let scale=style.effect_scale;
            p.size=(p.size*scale).min(512.);p.distance=(p.distance*scale).min(2048.);
            p.soften=(p.soften*scale).min(64.);
            p.pattern_size=p.pattern_size.map(|v|(v*scale).clamp(1.,512.));
            if matches!(p.kind,Kind::InnerGlow|Kind::OuterGlow){p.distance=0.;}
            if p.kind==Kind::Stroke{
                let s=sizes(&p);
                band.inner=band.inner.max(s.inner);band.outer=band.outer.max(s.outer);
            }
            let reach=match p.kind{
                Kind::Stroke|Kind::Watercolor|Kind::Bevel=>{
                    let n=p.size+p.soften+13.;edge=f64::max(edge,n);n
                }
                Kind::LineExtract=>p.size.round().clamp(1.,32.),
                Kind::DropShadow|Kind::InnerShadow|Kind::InnerGlow|Kind::OuterGlow|Kind::Satin=>p.size+p.distance+5.,
                _=>0.,
            };
            padding=f64::max(padding,reach);
            if matches!(p.kind,Kind::DropShadow|Kind::OuterGlow)||p.kind==Kind::Stroke&&p.side!=Side::Inside
                ||p.kind==Kind::Bevel&&p.bevel!=Bevel::Inner{extension=f64::max(extension,reach)}
            let frame=style.transparency_shapes&&p.align&&(matches!(p.kind,Kind::GradientOverlay|Kind::PatternOverlay|Kind::Tone)
                ||(p.kind==Kind::Bevel&&p.relief)||(p.kind==Kind::Stroke&&p.paint!=Paint::Solid));
            uses_frame|=frame;
            let angle=(if p.global{style.angle}else{p.angle}).to_radians();
            let altitude=(if p.global{style.altitude}else{p.altitude}).to_radians();
            let level=Curve::new(p.contour,p.curve.as_deref(),p.antialias);
            let shape=Curve::new(p.profile,p.shape_curve.as_deref(),p.shape_antialias);
            let paint=Pigment::build(&p)?;
            passes.push(Pass{paint,p,angle,altitude,level,shape,frame})
        }}
        for item in &passes{
            let p=&item.p;
            if p.kind==Kind::Bevel&&p.bevel==Bevel::Stroke{
                let reach=band.inner.max(band.outer)+p.soften+13.;
                edge=edge.max(reach);padding=padding.max(reach);extension=extension.max(reach);
            }
        }
        let gate=style.enabled&&style.blend_if.values().any(Gate::active);
        Ok(Self{style,passes,band,edge:edge.ceil()as usize,padding:padding.ceil()as u32,extension:extension.ceil()as u32,uses_frame,gate})
    }
    pub fn style(&self)->&Style{&self.style}
    pub fn padding(&self)->u32{self.padding}
    pub fn extension(&self)->u32{self.extension}
    pub fn needs_bounds(&self)->bool{self.uses_frame}
    pub fn full_surface(&self)->bool{self.style.enabled&&!self.style.transparency_shapes&&!self.passes.is_empty()}
    pub fn prepare(&self,source:&dyn Pixels,r:Rect)->Result<Block,String>{
        let [w,h]=source.size();
        if w>1<<24||h>1<<24||r.is_empty()||r.width>128||r.height>128||r.x>=w||r.y>=h{return Err(LIMIT.into())}
        let mut raw=vec![CLEAR;r.len()];
        let n=(w-r.x).min(r.width)as usize;
        for (j,row)in raw.chunks_exact_mut(r.width as usize).take((h-r.y)as usize).enumerate(){
            source.read(r.x,r.y+j as u32,&mut row[..n]);
        }
        let full=self.full_surface();
        let frame=Rect::new(0,0,w,h);
        let layer=if self.uses_frame{source.bounds()}else{frame};
        if !full&&raw.iter().all(|c|c[3]==0)&&(self.extension==0||layer.is_empty()){
            return Ok(Block{r,raw,records:vec![]})
        }
        let field=(self.edge!=0).then(||{
            let mut d=Field::read(source,r,self.edge,[0;2],full,false);
            d.boundary();let coverage=d.center(r);d.distance();(d,coverage)
        });
        let mut records=Vec::with_capacity(self.passes.len());
        for pass in &self.passes{
            let p=&pass.p;
            let frame=if pass.frame{layer}else{frame};
            let mut dots=vec![Dot::default();r.len()];
            match p.kind{
                Kind::Stroke|Kind::Watercolor|Kind::Bevel=>{
                    let (d,coverage)=field.as_ref().unwrap();
                    if p.kind==Kind::Bevel{pass.bevel(d,r,frame,self.band,&mut dots)}
                    else{pass.edge(d,coverage,r,frame,&raw,&mut dots,full)}
                }
                Kind::InnerShadow|Kind::InnerGlow|Kind::Satin|Kind::OuterGlow|Kind::DropShadow=>{
                    pass.shadow(source,r,&mut dots,full)
                }
                _=>pass.overlay(source,r,frame,&raw,&mut dots,full)
            }
            records.push(dots);
        }
        Ok(Block{r,raw,records})
    }
}
#[derive(Clone,Copy,Default)]
struct Dot{
    ink:Color,inside:u16,outside:u16,retain:Option<u16>,light:bool,
}
pub struct Block{r:Rect,raw:Vec<Color>,records:Vec<Vec<Dot>>}
impl Block{
    pub fn rect(&self)->Rect{self.r}
    pub fn bytes(&self)->usize{self.raw.len()*size_of::<Color>()+self.records.len()*self.r.len()*size_of::<Dot>()}
}
impl Pass{
    fn edge(&self,d:&Field,coverage:&[f32],r:Rect,frame:Rect,raw:&[Color],dots:&mut[Dot],full:bool){
        let p=&self.p;let band=sizes(p);
        let ramp=|f:f64|if p.antialias{unit(f+0.5)}else if f>=0.{1.}else{0.};
        for(i,out)in dots.iter_mut().enumerate(){
            let (col,row)=(i%r.width as usize,i/r.width as usize);
            let v=d.at(col,row);let (x,y)=(r.x+col as u32,r.y+row as u32);
            let a=if full{1.}else{norm(raw[i][3])};
            if p.kind==Kind::Watercolor{
                if a==0.{continue}
                let radius=p.size.max(0.01);let tail=unit(p.soften/radius.max(1.));
                let u=v/radius+(noise(x as i32,y as i32)-0.5)*p.noise*0.6;
                let f=unit((1.+tail-u)/(0.2+tail))*(-2.65*u.max(0.)).exp();
                if f<=0.{continue}
                let [r,g,b,_]=raw[i];let shade=white([r,g,b].map(|v|word(v as f64*0.7)));
                out.ink=mix(shade,self.paint.primary,p.density);out.inside=alpha(p.opacity*f);continue
            }
            if band.inner>0.&&a>0.{out.inside=alpha(p.opacity*ramp(band.inner-v));}
            if band.outer>0.&&a<1.{
                let exterior=(1.-coverage[i]as f64)/(1.-a);
                out.outside=alpha(p.opacity*ramp(band.outer+v)*exterior);
            }
            if out.inside!=0||out.outside!=0{out.ink=self.paint.at(p,x as f64+0.5,y as f64+0.5,frame);}
        }
    }
    fn shadow(&self,source:&dyn Pixels,r:Rect,dots:&mut[Dot],full:bool){
        let p=&self.p;
        let a=Field::shadow(source,r,p,self.angle,full,false);
        let b=(p.kind==Kind::Satin).then(||Field::shadow(source,r,p,self.angle,full,true));
        let outside=matches!(p.kind,Kind::OuterGlow|Kind::DropShadow);
        for (i,out)in dots.iter_mut().enumerate(){
            let mut v=b.as_ref().map_or(a[i],|b|(a[i]-b[i]).abs())as f64;
            if b.is_some()&&p.invert{v=1.-v}
            if v<=0.{continue}
            let value=self.level.at(v);if value<=0.{continue}
            let x=r.x+(i%r.width as usize)as u32;let y=r.y+(i/r.width as usize)as u32;
            let delta=noise(x as i32,y as i32)-0.5;
            let weight=alpha(unit(value+delta*p.noise*(value*3.).min(1.))*p.opacity);
            out.ink=self.paint.radial(p,1.-value,delta);
            if outside{out.outside=weight}else{out.inside=weight}
        }
    }
    fn overlay(&self,source:&dyn Pixels,r:Rect,frame:Rect,raw:&[Color],dots:&mut[Dot],full:bool){
        let p=&self.p;let fg=self.paint.primary;let bg=self.paint.secondary;
        let field=(p.kind==Kind::LineExtract).then(||Field::read(source,r,p.size.round().clamp(1.,32.)as usize,[0;2],false,true));
        let stair=|t:f64|{let n=p.levels.max(2)as f64-1.;(unit(t)*n).round()/n};
        for (i,out)in dots.iter_mut().enumerate(){
            let a=if full{1.}else{norm(raw[i][3])};if a==0.{continue}
            let (col,row)=(i%r.width as usize,i/r.width as usize);
            let (x,y)=((r.x+col as u32)as f64+0.5,(r.y+row as u32)as f64+0.5);
            let light=luma(raw[i])/MAX;
            out.inside=alpha(p.opacity);
            out.ink=match p.kind{
                Kind::LineExtract=>{
                    let f=field.as_ref().unwrap();
                    let edge=f.sobel(col,row)-p.range;let ink=p.density-f.at(col,row);
                    let v=match p.line_mode{LineMode::Both=>edge.max(ink),LineMode::Edge=>edge,LineMode::Ink=>ink};
                    let strength=if p.antialias{unit(v*p.depth)}else if v>0.{1.}else{0.};
                    if p.transparent{out.retain=Some(alpha(1.-p.opacity*(1.-strength)));fg}
                    else{mix(bg,fg,strength)}
                }
                Kind::Tone=>{
                    let d=match p.tone_source{ToneSource::Brightness=>unit(p.density*2.-light),ToneSource::Alpha=>a,ToneSource::Fixed=>p.density};
                    let mut col=self.paint.pattern(p,x,y,frame,if p.levels>1{stair(d)}else{d});
                    if p.transparent{out.retain=Some(alpha(1.-p.opacity*(1.-norm(col[3]))));col[3]=65535;}
                    col
                }
                Kind::LayerColor=>mix(fg,bg,light),
                Kind::Expression=>{
                    if a<p.spread{out.inside=0;out.retain=Some(alpha(1.-p.opacity));continue}
                    let u=match p.expression{Expression::Gray=>light,Expression::Poster=>stair(light),
                        Expression::Mono=>if light>=p.density{1.}else{0.}};
                    if p.transparent{out.retain=Some(alpha(1.-p.opacity*u));fg}else{mix(fg,bg,u)}
                }
                _=>self.paint.at(p,x,y,frame),
            };
        }
    }
}

/// Source and backdrop ranges are continuous in 16-bit space. The four
/// handles are expressed on the familiar 0..255 user interface scale.
pub fn split_weight(level:f64,range:Range)->f64{
    let [lo,fade_in,fade_out,hi]=range.map(f64::from);
    if level<lo||level>hi{0.}else if level<fade_in{(level-lo)/(fade_in-lo)}
    else if level>fade_out{(hi-level)/(hi-fade_out)}else{1.}
}
fn channel(c:Color,band:Band)->f64{
    (match band{Band::Gray=>luma(c),Band::Red=>c[0]as f64,Band::Green=>c[1]as f64,Band::Blue=>c[2]as f64})/257.
}
/// Current layer appearance, including any mask applied *after* effects.
/// under is the entry colour of a pass-through group for shallow knockout.
/// lost carries missing coverage where a clipped child cut through its base.
#[derive(Clone,Copy,Debug)]
pub struct Appearance{
    pub back:Color,pub under:Color,pub mode:Blend,pub fill:u16,pub opacity:u16,pub coverage:u16,pub lost:u16,
}
impl Default for Appearance{
    fn default()->Self{Self{back:CLEAR,under:CLEAR,mode:Blend::Normal,fill:65535,opacity:65535,coverage:65535,lost:0}}
}
#[derive(Clone,Copy,Default,Debug,PartialEq,Eq)]
pub struct Sample{pub pixel:Color,pub alpha:u16,pub deep:u16}

/// Evaluate a blend operation in a backdrop's colour space while retaining
/// only this pass's own alpha, so opacity does not affect the backdrop twice.
fn tone(back:Color,mut src:Color,mode:Blend,x:u32,y:u32)->Color{
    if mode==Blend::Normal||back[3]==0||src[3]==0{return src}
    let a=src[3];src[3]=65535;
    let mut rgb=blend_at(back,src,65535,mode,x,y);rgb[3]=a;rgb
}
fn join(a:Color,b:Color,amount_a:f64,amount_b:f64)->Color{
    let sum=amount_a+amount_b;
    if sum<=0.{return CLEAR}
    let mut color=[0;4];
    for k in 0..3{color[k]=word((a[k]as f64*amount_a+b[k]as f64*amount_b)/sum)}
    color[3]=alpha(sum);color
}
impl Program{
    fn weight(&self,raw:Color,old:Color)->f64{
        if !self.gate{return 1.}
        let mut gain=1.;
        for (&band,g)in &self.style.blend_if{
            if g.source!=OPEN{gain*=split_weight(channel(raw,band),g.source)}
            if g.under!=OPEN&&old[3]!=0{gain*=split_weight(channel(old,band),g.under)}
        }
        gain
    }
    /// Evaluate one pixel from a compatible prepared block. All gate and
    /// knockout operations see the unmodified backdrop.
    pub fn composite(&self,block:&Block,x:u32,y:u32,ap:Appearance)->Sample{
        let keep=Sample{pixel:ap.back,alpha:0,deep:0};
        let s=&self.style;
        if ap.coverage==0||ap.opacity==0||!block.r.contains(x,y)||s.enabled&&s.channels==[false;3]{return keep}
        let i=((y-block.r.y)*block.r.width+x-block.r.x)as usize;
        let raw=block.raw[i];
        let whole=self.full_surface();
        if raw[3]==0&&!whole&&block.records.is_empty()&&ap.lost==0&&s.transparency_shapes{return keep}
        let separate=!self.passes.is_empty()&&!s.interior_as_group&&ap.mode!=Blend::Normal;
        let mut body=if separate{tone(ap.back,raw,ap.mode,x,y)}else{raw};
        let shape=if whole{1.}else{norm(raw[3])};
        body[3]=if whole{mul(raw[3],ap.fill)}else if raw[3]==0{0}else{ap.fill};
        let mut outer=CLEAR;
        for (pass,records) in self.passes.iter().zip(&block.records){
            let d=records[i];let p=&pass.p;
            let mode=if d.light{p.light_blend}else{p.blend};
            if shape>0.{
                let a=body[3];
                if d.inside!=0{body=blend_at(body,d.ink,d.inside,mode,x,y);}
                if let Some(k)=d.retain{body[3]=mul(a,k);}
            }
            if d.outside!=0{
                let glue=p.kind==Kind::DropShadow&&!p.knockout&&shape>0.&&body[3]<65535;
                if shape>=1.&&!glue{continue}
                let base=if s.backdrop_effects{blend_at(ap.back,outer,65535,Blend::Normal,x,y)}else{outer};
                let mut color=tone(base,d.ink,mode,x,y);
                color[3]=mul(color[3],d.outside);
                outer=blend_at(outer,color,65535,Blend::Normal,x,y);
                if glue{body=blend_at(color,body,65535,Blend::Normal,x,y);}
            }
        }
        let mut mode=if separate{Blend::Normal}else{ap.mode};
        if s.backdrop_effects&&self.extension!=0&&mode!=Blend::Normal{
            body=tone(ap.back,body,mode,x,y);mode=Blend::Normal;
        }
        let mut paint=join(body,outer,shape*norm(body[3]),(1.-shape)*norm(outer[3]));
        let knockout=if s.enabled{s.knockout}else{Knockout::None};
        let weight=self.weight(if knockout==Knockout::None{paint}else{raw},ap.back);
        if weight<=0.{return keep}
        paint[3]=word(paint[3]as f64*weight);
        let opacity=mul(ap.opacity,ap.coverage);
        let effective=mul(paint[3],opacity);
        let mut dest=ap.back;
        let mut deep=0;
        if (knockout!=Knockout::None||ap.lost!=0)&&effective<65535{
            let cover=if !s.transparency_shapes{1.}else{shape};
            let gap=if knockout==Knockout::None{0.}else{(cover*norm(opacity)*weight-norm(effective)).max(0.)};
            let lost=norm(ap.lost)*norm(opacity)*weight*norm(ap.fill);
            let residual=1.-norm(effective);
            let amount=unit((gap+lost)/residual);
            let reveal=if knockout==Knockout::Shallow{unit(gap/residual)}else{0.};
            deep=alpha((amount-reveal)*residual);
            dest=join(dest,ap.under,norm(dest[3])*(1.-amount),norm(ap.under[3])*reveal);
        }
        let mut result=blend_at(dest,paint,opacity,mode,x,y);
        if s.enabled{
            for (k,&on)in s.channels.iter().enumerate(){if !on{result[k]=ap.back[k];}}
        }
        Sample{pixel:result,alpha:effective,deep}
    }
}
