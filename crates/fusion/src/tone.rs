//! Coarse alpha-weighted colour adaptation. It is computed once on the
//! original candidate, before masks, protection or edge controls are applied.
use super::*;

#[derive(Clone)]
pub(crate) struct Field {
    size:[usize;2],
    scale:[f32;2],
    cells:Arc<Vec<[i16;3]>>,
}
impl Field {
    pub fn bytes(&self)->usize{self.cells.len()*6}
    pub fn build(base:&Plane,src:&Plane,budget:usize,ctx:&Context)->Result<Option<Self>>{
        let [w,h]=src.size();
        if w.min(h)<8 || src.area==base.area {return Ok(None);}
        let side=((w.min(h)+20)/40).clamp(6,48);
        let [cols,rows]=[w,h].map(|n|n.div_ceil(side).max(2) as usize);
        let n=cols*rows;
        left(budget,n*64)?;
        let mut samples=buffer(n,[0_f64;4])?;
        let [x0,y0,_,_]=src.area;
        for y in 0..h {
            tick(ctx,y)?;
            let target=(y as usize*rows/h as usize)*cols;
            let mut x=0;
            while x<w {
                let a=base.pixels.row(x0 as u32+x,y0 as u32+y,base.area[2]as u32);
                let b=src.pixels.row(x,y,w);
                let width=a.len().min(b.len());
                for (i,(a,b)) in a.iter().zip(b).enumerate(){
                    let alpha=(a[3] as u32*b[3] as u32) as f64;
                    if alpha==0.{continue;}
                    let out=&mut samples[target+(x as usize+i)*cols/w as usize];
                    for k in 0..3{out[k]+=alpha*(a[k] as f64-b[k] as f64);}
                    out[3]+=alpha;
                }
                x+=width as u32;
            }
        }
        for cell in &mut samples {
            let limit=72.*257.*cell[3];
            for value in &mut cell[..3]{*value=value.clamp(-limit,limit);}
        }
        let mut blurred=buffer(n,[0_f64;4])?;
        for _ in 0..2{
            for y in 0..rows{
                tick(ctx,y as u32)?;
                for x in 0..cols{
                    let mut sum=[0.;4];
                    for v in y.saturating_sub(1)..=(y+1).min(rows-1){
                        for u in x.saturating_sub(1)..=(x+1).min(cols-1){
                            let cell=samples[v*cols+u];
                            for k in 0..4 {sum[k]+=cell[k];}
                        }
                    }
                    blurred[y*cols+x]=sum;
                }
            }
            std::mem::swap(&mut samples,&mut blurred);
        }
        drop(blurred);
        let mut cells=buffer(n,[0_i16;3])?;
        for (i,c) in samples.iter().enumerate(){
            if c[3]>0. {cells[i]=[0,1,2].map(|k|(c[k]/c[3]).round()as i16);}
        }
        Ok(Some(Self{size:[cols,rows],scale:[cols as f32/w as f32,rows as f32/h as f32],cells:Arc::new(cells)}))
    }

    #[inline]
    pub fn sample(&self,x:u32,y:u32)->[i16;3]{
        let [a,b]=[x,y].map(|p|p as f32+0.5);
        let [w,h]=self.size;
        let u=(a*self.scale[0]-0.5).max(0.);
        let v=(b*self.scale[1]-0.5).max(0.);
        let x=u as usize;
        let y=v as usize;
        let x1=(x+1).min(w-1);
        let y1=(y+1).min(h-1);
        let u=u.fract();
        let v=v.fract();
        [0,1,2].map(|k|{
            let row=|j:usize|{
                let p=self.cells[j*w+x][k]as f32;
                p+u*(self.cells[j*w+x1][k]as f32-p)
            };
            let a=row(y);
            (a+v*(row(y1)-a)).round()as i16
        })
    }
}
