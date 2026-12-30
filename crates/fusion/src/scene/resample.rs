//! Reduce colour, coverage and correction together. A hidden photograph
//! cannot tint the remaining pixels. Protected and unprotected variants
//! share sampling positions, while the user's RGBA edits bypass the fade.
use super::*;
use crate::sampling::{Kernel,Sum};

#[derive(Default)]
struct Associated {
    color:Sum,
    shifts:[i64;3],
}
impl Associated {
    #[inline]
    fn add(&mut self,pixel:Color,delta:[i16;3],alpha:u64,tinted:u64) {
        self.color.add(pixel,alpha);
        for (value,d) in self.shifts.iter_mut().zip(delta){*value+=tinted as i64*i64::from(d);}
    }
    fn finish(&self,mask:u64,area:u64)->Cell{
        if mask==0||area==0{return UNTOUCHED;}
        let mut rgba=self.color.color(area);
        rgba[3]=((self.color.alpha*65535+mask/2)/mask)as u16;
        let a=self.color.alpha.max(1) as i64;
        let shift=self.shifts.map(|n|((n+n.signum()*(a/2))/a).clamp(-18504,18504)as i16);
        cell(rgba,shift,((mask+area/2)/area)as u16)
    }
}
impl Layer {
    pub fn has_paint(&self)->bool{self.edits.is_some()}
    pub fn draw_flags(&self,view:View)->u32{
        self.flags()|if view.scaled(){FILTERED}else{0}
    }

    /// The native-size path walks complete tile spans. Scaled tiles are
    /// filtered once before crossing the UI/render boundary.
    pub fn read_row(&self,view:View,y:u32,start:u32,width:u32,ctx:&Context,
        mut put:impl FnMut(usize,Cell,Cell,[u32;2]))->Result<()> {
        let ky=view.axis(1,y);
        if view.scaled(){
            let mut work=0;
            for i in 0..width{
                let kx=view.axis(0,start+i);
                let (raw,locked,paint)=self.gather(kx,ky,ctx,&mut work)?;
                put(i as usize,raw,locked,paint);
            }
        }else{
            let x=view.area[0]+start as i32;
            let y=ky.first;
            self.src.each(x,y,width,|i,pixel|{
                let sx=x+i as i32;
                let raw=self.from_pixel(sx,y,pixel);
                put(i,raw,self.guard(sx,y),[0;2]);
            });
        }
        Ok(())
    }

    fn gather(&self,kx:Kernel,ky:Kernel,ctx:&Context,work:&mut u32)->Result<(Cell,Cell,[u32;2])>{
        let mut raw=Associated::default();
        let mut locked=Associated::default();
        let mut manual=Sum::default();
        let mut weight=0u64;
        let mut masks=0u64;
        let [x0,y0,w,h]=self.src.area;
        for y in ky.first..=ky.last{
            if ky.last-ky.first>=8{crate::sampling::account(work,kx,ctx)?;}
            let wy=ky.weight(y);
            self.src.each(kx.first,y,(kx.last+1-kx.first)as u32,|i,color|{
                let x=kx.first+i as i32;
                let t=u64::from(wy*kx.weight(x));
                let included=x>=x0 && y>=y0 && x<x0+w && y<y0+h;
                if included{weight+=t;}
                if let Some(p)=self.edits.as_ref().and_then(|e|e.color(x,y)){
                    manual.add(p,t*u64::from(p[3]));
                    return;
                }
                if !included{return;}
                let coverage=self.coverage(x,y);
                if coverage==0{return;}
                masks+=t*u64::from(coverage);
                let a=t*u64::from(mul(color[3],coverage));
                let shift=self.tone.as_ref().map_or([0;3],|f|f.sample((x-x0)as u32,(y-y0)as u32));
                raw.add(color,shift,a,a);
                if let Some(g)=&self.lock{
                    let k=g.strength.at(x,y);
                    let blended=mix(color,g.pixels.sample(x,y),k);
                    let alpha=t*u64::from(mul(blended[3],coverage));
                    let tint=t*u64::from(mul(mul(color[3],65535-k),coverage));
                    locked.add(blended,shift,alpha,tint.min(alpha));
                }
            });
        }
        let protected=if self.lock.is_some(){locked.finish(masks,weight)}else{UNTOUCHED};
        let paint=pack(manual.color(u64::from(kx.total*ky.total)));
        Ok((raw.finish(masks,weight),protected,paint))
    }
}
