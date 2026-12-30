//! Estimate a low-frequency background from clear reference samples.
//! A global colour consensus rejects isolated painted features. A spatial
//! pyramid fills gaps so every tile sees the same field at shared edges.
use super::*;

#[derive(Default,Clone,Copy)]
struct Bin{
    sum:[f64;3],
    square:f64,
    count:u32,
}
impl Bin{
    fn add(&mut self,p:Rgb){
        for (a,b) in self.sum.iter_mut().zip(p){*a+=b as f64;}
        self.square+=dot(p,p)as f64;self.count+=1;
    }
    fn mean(&self)->Rgb{self.sum.map(|n|(n/self.count.max(1)as f64)as f32)}
    fn point(self)->Rgba{
        if self.count==0{return [0.;4];}
        let center=self.mean();
        let variance=(self.square/self.count as f64-dot(center,center)as f64).max(0.)as f32;
        [center[0],center[1],center[2],1.-ease(0.0016,0.020,variance)]
    }
}

#[derive(Default)]
pub(super) struct Field{
    cols:usize,
    rows:usize,
    cell:f32,
    data:Vec<Rgba>,
}
fn blend(cells:&[Rgba],cols:usize,rows:usize,x:f32,y:f32)->Rgba{
    let u=x.clamp(0.,(cols-1)as f32);let v=y.clamp(0.,(rows-1)as f32);
    let i=u.floor()as usize;let j=v.floor()as usize;
    let right=(i+1).min(cols-1);let bottom=(j+1).min(rows-1);
    let a=u-i as f32;let b=v-j as f32;
    std::array::from_fn(|k|{
        let upper=cells[j*cols+i][k]*(1.-a)+cells[j*cols+right][k]*a;
        let lower=cells[bottom*cols+i][k]*(1.-a)+cells[bottom*cols+right][k]*a;
        upper+(lower-upper)*b
    })
}
fn populate(cells:&mut [Rgba],cols:usize,rows:usize){
    if cells.len()<=1{return;}
    let w=cols.div_ceil(2);let h=rows.div_ceil(2);
    let mut reduced=vec![[0.;4];w*h];
    for (i,src) in cells.iter().enumerate(){
        let group=(i/cols/2)*w+(i%cols/2);
        let d=&mut reduced[group];
        for k in 0..3{d[k]+=src[k]*src[3];}
        d[3]+=src[3];
    }
    for p in &mut reduced{
        let mass=p[3];
        if mass>0.{
            for c in &mut p[..3]{*c/=mass;}
            p[3]=unit(mass);
        }
    }
    populate(&mut reduced,w,h);
    for (i,dst) in cells.iter_mut().enumerate(){
        if dst[3]>=0.999{continue;}
        let x=(i%cols)as f32*0.5-0.25;let y=(i/cols)as f32*0.5-0.25;
        let coarse=blend(&reduced,w,h,x,y);
        let trust=dst[3];
        for k in 0..4{dst[k]=coarse[k]+(dst[k]-coarse[k])*trust;}
    }
}

impl Field{
    pub fn bytes(&self)->usize{self.data.len()*size_of::<Rgba>()}
    pub fn known(&self)->bool{!self.data.is_empty()}
    pub fn at(&self,x:u32,y:u32)->Rgba{
        if !self.known(){return [1.,1.,1.,0.];}
        blend(&self.data,self.cols,self.rows,(x as f32+0.5)/self.cell-0.5,(y as f32+0.5)/self.cell-0.5)
    }
    pub fn estimate(job:&Inputs<'_>,room:usize)->Result<Self>{
        let [width,height]=job.size;
        let longest=width.max(height);
        let step=longest.div_ceil(1152);
        let cell=longest.div_ceil(72).max(6);
        let cols=width.div_ceil(cell)as usize;
        let rows=height.div_ceil(cell)as usize;
        left(room,(cols*rows)*160+(128<<10))?;
        let mut hist=buffer(32768,0u32)?;
        let mut rough=buffer(cols*rows,Bin::default())?;
        let visit=|margin:u32,f:&mut dyn FnMut(usize,Rgb)|->Result<()>{
            for y in (0..height).step_by(step as usize){
                job.ctx.checkpoint()?;
                for x in (0..width).step_by(step as usize){
                    let (pixel,guide)=job.sample(x,y);
                    if pixel[3]<0.9||guide[3]>0.014{continue;}
                    if margin>0{
                        let left=x.saturating_sub(margin);let top=y.saturating_sub(margin);
                        let right=(x+margin).min(width-1);let bottom=(y+margin).min(height-1);
                        if [(left,y),(right,y),(x,top),(x,bottom)].into_iter().any(|(i,j)|job.sample(i,j).1[3]>0.04){
                            continue;
                        }
                    }
                    let index=(y/cell)as usize*cols+(x/cell)as usize;
                    f(index,rgb(pixel));
                }
            }
            Ok(())
        };
        let mut used=0u32;
        let mut margin=job.reach;
        loop{
            visit(margin,&mut |cell,p|{
                let [r,g,b]=p.map(|v|(unit(v)*31.999)as usize);
                hist[(r<<10)|(g<<5)|b]+=1;
                rough[cell].add(p);
                used+=1;
            })?;
            if used!=0||margin==0{break;}
            margin=0;
        }
        if used==0{return Ok(Self::default());}
        let Some((best,&mass))=hist.iter().enumerate().max_by_key(|(_,n)|**n)else{return Ok(Self::default());};
        let mode=[best>>10,(best>>5)&31,best&31].map(|n|(n as f32+0.5)/32.);
        let flat=mass as f32/used as f32>=0.60;
        let means=rough.iter().map(Bin::mean).collect::<Vec<_>>();
        let mut refined=buffer(cols*rows,Bin::default())?;
        visit(margin,&mut|i,c|{
            let expected=if flat{mode}else{means[i]};
            if error(c,expected)<0.115{refined[i].add(c);}
        })?;
        let mut data=refined.into_iter().map(Bin::point).collect::<Vec<_>>();
        if !data.iter().any(|p|p[3]>0.){return Ok(Self::default());}
        populate(&mut data,cols,rows);
        Ok(Self{cols,rows,cell:cell as f32,data})
    }
}
