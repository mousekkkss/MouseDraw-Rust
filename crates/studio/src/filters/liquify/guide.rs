use super::*;
use mousedraw_canvas::{rgba16,rgba8,blend,Blend,Color};

#[derive(Clone,PartialEq)]
pub(in crate::filters) struct Guide{
    pub grid:bool,pub grid_step:u32,pub line:[u8;3],
    pub freeze:bool,pub tint:[u8;3],pub strength:f32,
    pub backdrop:bool,pub reference:Option<u64>,pub above:bool,pub opacity:f32,
}
impl Default for Guide{
    fn default()->Self{Self{grid:false,grid_step:32,line:[20,21,27],
        freeze:true,tint:[241,65,89],strength:0.45,backdrop:false,reference:None,above:false,opacity:0.52}}
}
fn over(a:Color,b:[u8;3],fraction:f32)->Color{
    blend(a,rgba16([b[0],b[1],b[2],255]),(fraction*65535.).round()as u16,Blend::Normal)
}
impl Guide{
    pub(super) fn active(&self)->bool{self.grid||self.freeze||self.backdrop}
    pub(in crate::filters) fn paint(&self,step:&Step,doc:&Document,image:&mut fx::Proof,ctx:&mousedraw_workset::Context)->Result<(),String>{
        let Op::Liquify(m)=&step.op else{return Ok(())};
        let Some(g)=m.grid()else{return Ok(())};
        if !self.backdrop&&!self.grid&&(!self.freeze||!g.protected()){return Ok(())}
        let backdrop=if self.backdrop{
            let id=self.reference.unwrap_or(doc.active);
            let range=if self.reference.is_none(){fx::retouch::Range::All}else{fx::retouch::Range::Current};
            let source=fx::retouch::Reference::from_doc(doc,id,false,range,false)?;
            Some(fx::retouch::Sampler::new(source,fx::retouch::Map::default(),false)?.sparse())
        }else{None};
        let mut backdrop=backdrop;
        let [w,h]=image.size;
        let [width,height]=doc.dimensions().map(f64::from);
        let scale=width/w as f64;
        let pitch=(self.grid_step.max(1)as f64).max(3.*scale);
        let opacity=(self.opacity*65535.).round()as u16;
        for y in 0..h{
            ctx.checkpoint()?;
            for x in 0..w{
                let i=(y*w+x)as usize;
                let u=(x as f64+0.5)/w as f64;let v=(y as f64+0.5)/h as f64;
                let [dx,dy,f]=g.sample([u,v]);
                let mut p=rgba16(image.after[i]);
                if let Some(ref mut r)=backdrop{
                    let mut reference=r.get(u*width-0.5,v*height-0.5);
                    p=if self.above{blend(p,reference,opacity,Blend::Normal)}else{
                        reference[3]=mousedraw_canvas::mul(reference[3],opacity);blend(reference,p,65535,Blend::Normal)
                    };
                }
                if self.freeze&&f>0.{p=over(p,self.tint,self.strength*f as f32);}
                if self.grid{
                    let phase=|a:f64|(a-(a/pitch).round()*pitch).abs()/scale;
                    let d=phase((u+dx)*width).min(phase((v+dy)*height));
                    if d<1.{p=over(p,self.line,(1.-d)as f32*0.86);}
                }
                image.after[i]=rgba8(p);
            }
        }
        Ok(())
    }
}
