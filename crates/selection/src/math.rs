use super::*;
use mousedraw_canvas::{Blend,CLEAR,Color,Depth,Document,Tiles,Tile,blend_at,rgba16,rgba8};
use std::{collections::BTreeSet,sync::Arc};

#[derive(Clone,Copy,Debug,PartialEq)]
pub enum Arithmetic{
    Blend(Blend),
    Plus{scale:f32,offset:f32},
    Minus{scale:f32,offset:f32},
}
#[derive(Clone,Copy,Debug)]
pub struct Calculation{
    pub base:Input,
    pub front:Input,
    pub gate:Option<Input>,
    pub mode:Arithmetic,
    pub opacity:u16,
    pub preserve_alpha:bool,
}
impl Default for Calculation{
    fn default()->Self{
        Self{base:Input::default(),front:Input::default(),gate:None,mode:Arithmetic::Blend(Blend::Multiply),opacity:FULL,preserve_alpha:false}
    }
}
impl Calculation{
    fn pixel(&self,d:Color,s:Color,mask:u16,[x,y]:Coord)->Color{
        let opacity=mul(self.opacity,mask);
        if opacity==0||s[3]==0||self.preserve_alpha&&d[3]==0{return d;}
        let preserve=self.preserve_alpha;
        match self.mode{
            Arithmetic::Blend(mode)=>{
                let mut back=d;
                if preserve{back[3]=FULL;}
                let mut value=blend_at(back,s,opacity,mode,x,y);
                if preserve{value[3]=d[3];}
                value
            }
            Arithmetic::Minus{scale,offset}|Arithmetic::Plus{scale,offset}=>{
                let sign=if matches!(self.mode,Arithmetic::Minus{..}){-1.}else{1.};
                let a=s[3] as f64*opacity as f64/(65535.*65535.);
                let b=d[3] as f64/65535.;
                let alpha=if preserve{b}else{a+b*(1.-a)};
                let blend=if preserve{a}else{a/alpha};
                let mut pixel=d;
                for i in 0..3 {
                    let base=d[i] as f64;
                    let v=((base+sign*s[i] as f64)/scale as f64+257.*offset as f64).clamp(0.,65535.);
                    pixel[i]=word(base+(v-base)*blend);
                }
                pixel[3]=word(alpha*65535.);
                pixel
            }
        }
    }
}
fn store(out:&mut Tiles,key:Coord,mut pixels:Vec<Color>,depth:Depth,bytes:&mut usize,work:Work<'_>)->Result<()>{
    if depth==Depth::Eight{for p in &mut pixels{*p=rgba16(rgba8(*p));}}
    if pixels.iter().all(|p|*p==CLEAR){return Ok(());}
    *bytes+=tiles::BYTES;
    work.reserve(*bytes)?;
    out.set(key,Some(Arc::new(Tile::from_pixels(pixels).unwrap())));
    Ok(())
}
fn visit(
    sources:&[Reader<'_>],dense:bool,work:Work<'_>,
    mut f:impl FnMut(Coord,Work<'_>)->Result<()>
)->Result<()>{
    work.check()?;
    let work=work.reserve(tiles::BYTES*(sources.len()+1))?;
    if dense{
        let [w,h]=sources[0].size();
        for y in 0..h.div_ceil(EDGE){
            for x in 0..w.div_ceil(EDGE){work.check()?;f([x,y],work)?;}
        }
    }else{
        let mut keys=BTreeSet::new();
        for reader in sources{
            let remaining=work.reserve(keys.len()*64)?;
            keys.extend(reader.keys(remaining)?);
        }
        let work=work.reserve(keys.len()*64)?;
        for key in keys{work.check()?;f(key,work)?;}
    }
    Ok(())
}
pub fn calculate(doc:&Document,c:Calculation,work:Work<'_>)->Result<Tiles>{
    if let Arithmetic::Minus{scale,offset}|Arithmetic::Plus{scale,offset}=c.mode
        && (!(1.0..=2.0).contains(&scale)||!(-255.0..=255.0).contains(&offset)){return Err(INVALID.into());}
    let mut sources=vec![Reader::new(doc,c.base.source)?,Reader::new(doc,c.front.source)?];
    if let Some(mask)=c.gate{sources.push(Reader::new(doc,mask.source)?);}
    let gate=|p|if let Some(input)=c.gate{
        let value=sources[2].component(p,input.component,false);
        if input.invert{!value}else{value}
    }else{FULL};
    let mut out=Tiles::default();
    let mut bytes=0;
    let base=sources[0].plane(sources[0].base(),c.base);
    let front=sources[1].plane(sources[1].base(),c.front);
    let dense=base!=CLEAR || front!=CLEAR && !c.preserve_alpha;
    visit(&sources,dense,work,|key,work|{
        let frames:Vec<_>=sources.iter().map(|reader|reader.tile(key)).collect();
        let [w,h]=doc.tile_size(key);
        let mut page=vec![CLEAR;PIXELS];
        for y in 0..h as usize{
            for x in 0..w as usize{
                let i=y*SIDE+x;
                let d=sources[0].plane(frames[0][i],c.base);
                let s=sources[1].plane(frames[1][i],c.front);
                let a=gate(frames.get(2).map_or(CLEAR,|m|m[i]));
                page[i]=c.pixel(d,s,a,[key[0]*EDGE+x as u32,key[1]*EDGE+y as u32]);
            }
        }
        store(&mut out,key,page,doc.depth,&mut bytes,work)
    })?;
    Ok(out)
}
pub fn split(doc:&Document,source:Source,work:Work<'_>)->Result<[Tiles;4]>{
    let reader=Reader::new(doc,source)?;
    if reader.monochrome(){return Err("分离通道需要彩色来源".into());}
    let mut result:[Tiles;4]=Default::default();
    let mut bytes=0;
    visit(&[reader],reader.base()!=CLEAR,work,|key,work|{
        let pixels=reader.tile(key);
        let [w,h]=doc.tile_size(key);
        for (c,target) in result.iter_mut().enumerate(){
            let mut page=vec![CLEAR;PIXELS];
            for y in 0..h as usize{
                for x in 0..w as usize{
                    let i=y*SIDE+x;
                    let v=pixels[i][c];
                    if v!=0{page[i]=[FULL,FULL,FULL,v];}
                }
            }
            store(target,key,page,doc.depth,&mut bytes,work)?;
        }
        Ok(())
    })?;
    Ok(result)
}
pub fn merge(doc:&Document,rgb:[Input;3],alpha:Option<Input>,work:Work<'_>)->Result<Tiles>{
    let inputs:Vec<_>=rgb.into_iter().chain(alpha).collect();
    let sources:Vec<_>=inputs.iter().map(|v|Reader::new(doc,v.source)).collect::<Result<_>>()?;
    let get=|i:usize,p:Color|{
        let value=sources[i].component(p,inputs[i].component,false);
        if inputs[i].invert{!value}else{value}
    };
    let dense=alpha.is_none()||sources.iter().enumerate().any(|(i,r)|get(i,r.base())!=0);
    let mut bytes=0;
    let mut out=Tiles::default();
    visit(&sources,dense,work,|key,work|{
        let mut page=vec![CLEAR;PIXELS];
        let [w,h]=doc.tile_size(key);
        for (i,reader) in sources.iter().enumerate(){
            let pixels=reader.tile(key);
            for y in 0..h as usize{
                for x in 0..w as usize{
                    let k=y*SIDE+x;
                    page[k][i]=get(i,pixels[k]);
                    if alpha.is_none(){page[k][3]=FULL;}
                }
            }
        }
        store(&mut out,key,page,doc.depth,&mut bytes,work)
    })?;
    Ok(out)
}
