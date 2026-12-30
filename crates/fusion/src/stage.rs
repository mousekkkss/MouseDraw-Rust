//! View-sized scene snapshot for low-latency comparison and edge controls.
//! Candidate samples are tightly cropped. An unprotected candidate needs no
//! second image, and an off-screen candidate needs no image at all.
use super::*;
use crate::scene::{Cell,UNTOUCHED,pack,unpack,shade};

struct Span{
    layer:usize,
    rect:[u32;4],
    start:u32,
    guard:u32,
    paint:u32,
}
pub(crate) struct Data {
    scene:Arc<()>,
    spans:Vec<Span>,
    pub base:Vec<[u32;2]>,
    pub samples:Vec<Cell>,
    pub words:usize,
    pub budget:usize,
}
#[derive(Clone)]
pub struct Stage {
    pub(crate) data:Arc<Data>,
    pub(crate) view:View,
}
const NONE:u32=u32::MAX;
const STEP:usize=9;
const HEADER:usize=4;

impl Scene {
    pub fn stage(&self,view:View,budget:usize,ctx:&Context)->Result<Stage>{
        ctx.checkpoint()?;
        let n=view.validate()?;
        inside(view.area,self.size)?;
        let mut spans=Vec::new();
        let mut count=0usize;
        let mut words=HEADER;
        let mut room=left(budget,n*8+self.layers.len()*128)?;
        for (i,l) in self.layers.iter().enumerate(){
            let Some(rect)=view.projected(l.rect())else{continue;};
            let [_,_,w,h]=rect;
            let pixels=(w*h) as usize;
            let source=pixels*if l.has_guard(){2}else{1};
            let manual=if view.scaled()&&l.has_paint(){pixels.div_ceil(2)}else{0};
            let size=source+manual;
            let start=count;
            count=count.checked_add(size).filter(|n|*n<u32::MAX as usize).ok_or(BUDGET)?;
            room=left(room,size*16)?;
            words+=STEP+(w+h) as usize;
            let guard=if l.has_guard(){(start+pixels)as u32}else{NONE};
            let paint=if manual>0{(start+source)as u32}else{NONE};
            spans.push(Span{layer:i,rect,start:start as u32,guard,paint});
        }
        left(room,words*4+16)?;
        let [w,h]=view.size;
        let mut base=buffer(n,[0u32;2])?;
        for y in 0..h{
            tick(ctx,y)?;
            self.base().read_row(view,y,ctx,|i,c|base[(y*w)as usize+i]=pack(c))?;
        }
        let mut samples=buffer(count.max(1),UNTOUCHED)?;
        for s in &spans{
            let l=&self.layers[s.layer];
            let [left,top,w,h]=s.rect;
            for y in 0..h{
                tick(ctx,y)?;
                l.read_row(view,top+y,left,w,ctx,|i,raw,guard,paint|{
                    let p=y*w+i as u32;
                    samples[(s.start+p)as usize]=raw;
                    if s.guard!=NONE{samples[(s.guard+p)as usize]=guard;}
                    if s.paint!=NONE{
                        let pair=((p%2)*2)as usize;
                        samples[(s.paint+p/2)as usize][pair..pair+2].copy_from_slice(&paint);
                    }
                })?;
            }
        }
        ctx.checkpoint()?;
        Ok(Stage{view,data:Arc::new(Data{scene:self.id.clone(),spans,base,samples,words,budget})})
    }
}
impl Stage {
    pub fn size(&self)->[u32;2]{self.view.size}
    pub fn view(&self)->View{self.view}
    pub fn set_compare(&mut self,t:Option<f32>){
        self.view.compare=t.filter(|p|p.is_finite()).map(|p|p.clamp(0.,1.));
    }
    pub fn bytes(&self)->usize{
        let d=&self.data;
        d.base.len()*8+d.samples.len()*16+d.spans.len()*128
    }
    pub(crate) fn params(&self,scene:&Scene)->Result<Vec<u32>>{
        let d=&self.data;
        if !Arc::ptr_eq(&d.scene,&scene.id){return Err(STALE.into());}
        let mut words=buffer(d.words,0u32)?;
        words[0]=self.view.size[0];
        words[1]=self.view.split();
        words[2]=d.spans.len()as u32;
        let mut start=HEADER+d.spans.len()*STEP;
        for (i,s) in d.spans.iter().enumerate(){
            let l=&scene.layers[s.layer];
            let base=HEADER+i*STEP;
            words[base..base+4].copy_from_slice(&s.rect);
            words[base+4..base+STEP].copy_from_slice(&[s.start,s.guard,start as u32,l.draw_flags(self.view),s.paint]);
            for axis in [0,1]{
                for j in 0..s.rect[axis+2]{
                    words[start]=self.view.axis(axis,s.rect[axis]+j).edge(l.edge,axis);
                    start+=1;
                }
            }
        }
        Ok(words)
    }

    /// Premultiplied sRGBA8 bytes for an egui ColorImage. The same packed
    /// source and per-axis weights are used by the fragment shader.
    pub fn cpu(&self,scene:&Scene,budget:usize,ctx:&Context)->Result<Vec<u8>>{
        ctx.checkpoint()?;
        let d=&self.data;
        let [w,h]=self.view.size;
        left(budget,d.words*4+w as usize*8+d.base.len()*4)?;
        let params=self.params(scene)?;
        let mut out=buffer(d.base.len()*4,0u8)?;
        let mut row=buffer(w as usize,CLEAR)?;
        let split=params[1];
        for y in 0..h{
            tick(ctx,y)?;
            let start=(y*w)as usize;
            for (dst,&raw) in row.iter_mut().zip(&d.base[start..]){*dst=unpack(raw);}
            for (i,s) in d.spans.iter().enumerate(){
                let [x0,y0,width,height]=s.rect;
                if y<y0||y>=y0+height||x0+width<=split{continue;}
                let index=HEADER+i*STEP;
                let off=params[index+6]as usize;
                let flags=params[index+7];
                if flags as u16==0{continue;}
                let ay=params[off+width as usize+(y-y0)as usize];
                for x in split.saturating_sub(x0)..width{
                    let at=(y-y0)*width+x;
                    let src=d.samples[(s.start+at)as usize];
                    let guard=if flags&(1<<16)!=0&&s.guard!=NONE{
                        d.samples[(s.guard+at)as usize]
                    }else{UNTOUCHED};
                    let paint=if s.paint!=NONE{
                        let pairs=d.samples[(s.paint+at/2)as usize];
                        if at%2==0{[pairs[0],pairs[1]]}else{[pairs[2],pairs[3]]}
                    }else{[0;2]};
                    let pixel=&mut row[(x0+x)as usize];
                    *pixel=shade(*pixel,src,guard,paint,params[off+x as usize],ay,flags);
                }
            }
            for (&color,bytes) in row.iter().zip(out[4*start..].chunks_exact_mut(4)){
                bytes.copy_from_slice(&premul(color));
            }
        }
        ctx.checkpoint()?;
        Ok(out)
    }
}
