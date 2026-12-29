//! Dodge/burn and local shape edits use the common device sampler. A dab is
//! fully computed before writes, including when it straddles a tile seam.
use super::*;
pub(super) struct Local{
    kind:Kind,sampler:Option<PreviewSampler>,strength:f64,
    last:Option<[f64;2]>,
    scratch:Vec<Color>,dabs:Vec<Dab>,
}
fn pixel(target:&Target,x:i64,y:i64)->Color{
    let u=x.clamp(0,target.doc.width as i64-1) as u32;
    let v=y.clamp(0,target.doc.height as i64-1) as u32;
    target.work.tile(tiles::coord(u,v)).map_or(target.empty,|t|t.pixels()[tiles::offset(u,v)])
}
fn combine(c:Color,weights:[f64;4],sources:[Color;4],mix:f64,mask:bool)->Color{
    let keep=c[3] as f64*(1.-mix);
    let weight=[0,1,2,3].map(|i|sources[i][3] as f64*weights[i]*mix);
    let sum=keep+weight.iter().sum::<f64>();
    let a=word(sum);
    if a==0||mask{return [0,0,0,a]}
    let [r,g,b]=[0,1,2].map(|i|{
        let mut n=c[i] as f64*keep;
        for k in 0..4{n+=sources[k][i] as f64*weight[k]}
        word(n/sum)
    });
    [r,g,b,a]
}
fn push(t:&Target,x:f64,y:f64)->Color{
    let left=x.floor() as i64;let top=y.floor() as i64;
    let u=x-left as f64;let v=y-top as f64;
    let samples=[pixel(t,left,top),pixel(t,left+1,top),pixel(t,left,top+1),pixel(t,left+1,top+1)];
    combine(CLEAR,[(1.-u)*(1.-v),u*(1.-v),(1.-u)*v,u*v],samples,1.,t.doc.edit_mask)
}
fn tone(c:Color,kind:Kind,f:f64,mask:bool)->Color{
    let target=if kind==Kind::Dodge{MAX}else{0.};
    let mix=|v:u16|word(v as f64+(target-v as f64)*0.17*f);
    if mask{[0,0,0,mix(c[3])]}else if c[3]==0{c}else{[mix(c[0]),mix(c[1]),mix(c[2]),c[3]]}
}
impl Local{
    pub(super) fn new(kind:Kind,brush:Brush,size:Coord,seed:u64,strength:f32)->Self{
        let sampler=PreviewSampler::new(brush,Tool::Brush,[65535;4],seed,size);
        Self{kind,sampler:Some(sampler),strength:strength as f64,last:None,scratch:vec![],dabs:vec![]}
    }
    pub(super) fn next(&mut self,points:&[InkPoint],up:Option<InkPoint>,t:&mut Target,ctx:&Context)->Result<(),String>{
        let mut dabs=std::mem::take(&mut self.dabs);
        for &p in points{
            ctx.checkpoint()?;
            self.sampler.as_mut().ok_or("修饰笔触已经结束")?.push_into(p,&mut dabs);
            for d in dabs.drain(..){self.apply(t,d,ctx)?}
        }
        if let Some(p)=up&&let Some(sampler)=self.sampler.take(){
            sampler.finish_at_into(p,&mut dabs);
            for d in dabs.drain(..){self.apply(t,d,ctx)?}
        }
        self.dabs=dabs;
        Ok(())
    }
    fn apply(&mut self,t:&mut Target,d:Dab,ctx:&Context)->Result<(),String>{
        ctx.checkpoint()?;
        let center=[d.x as f64,d.y as f64];
        let prev=self.last.replace(center).unwrap_or(center);
        let [dx,dy]=[0,1].map(|i|center[i]-prev[i]);
        if self.kind==Kind::Push&&dx==0.&&dy==0.{return Ok(())}
        let power=d.opacity as f64*self.strength;
        if power<=0.{return Ok(())}
        let [cx,cy]=center;
        let radius=(d.radius as f64).clamp(0.1,600.);
        let major=radius+0.5;
        let x0=(cx-major).floor() as u32;let y0=(cy-major).floor() as u32;
        let x1=((cx+major).ceil() as u32).min(t.doc.width);
        let y1=((cy+major).ceil() as u32).min(t.doc.height);
        if x0>=x1||y0>=y1{return Ok(())}
        let w=(x1-x0) as usize;
        let n=w*(y1-y0) as usize;
        if self.scratch.capacity()<n{self.scratch.reserve_exact(n-self.scratch.len())}
        self.scratch.clear();
        let softness=(radius*(1.-d.hardness as f64)).max(1.);
        let (sin,cos)=(d.angle as f64).sin_cos();let ratio=(d.ratio as f64).max(0.01);
        let mask=t.doc.edit_mask;
        for y in y0..y1{
            if y&31==0{ctx.checkpoint()?}
            let v=y as f64+0.5-cy;
            let mut x=x0;
            while x<x1{
                let key=tiles::coord(x,y);
                let page=t.work.tile(key);
                let stop=((key[0]+1)*EDGE).min(x1);
                let start=tiles::offset(x,y);
                for i in 0..stop-x{
                    let old=page.map_or(t.empty,|p|p.pixels()[start+i as usize]);
                    let px=x+i;let u=px as f64+0.5-cx;
                    let distance=((cos*u+sin*v).powi(2)+((cos*v-sin*u)/ratio).powi(2)).sqrt();
                    let weight=power*((major-distance)/softness).clamp(0.,1.);
                    let changed=if weight==0.{old}else{match self.kind{
                        Kind::Burn|Kind::Dodge=>tone(old,self.kind,weight,mask),
                        Kind::Push=>push(t,px as f64-dx*weight,y as f64-dy*weight),
                        Kind::Blur|Kind::Sharpen=>{
                            let (i,j)=(px as i64,y as i64);
                            let source=[pixel(t,i-1,j),pixel(t,i+1,j),pixel(t,i,j-1),pixel(t,i,j+1)];
                            let mix=if self.kind==Kind::Sharpen{-0.6*weight}else{weight};
                            combine(old,[0.25;4],source,mix,mask)
                        }
                        _=>unreachable!()
                    }};
                    self.scratch.push(changed)
                }
                x=stop;
            }
        }
        for (row,y) in self.scratch.chunks_exact(w).zip(y0..y1){
            let mut x=x0;
            while x<x1{
                let key=tiles::coord(x,y);
                let stop=((key[0]+1)*EDGE).min(x1);
                let range=&row[(x-x0) as usize..(stop-x0) as usize];
                let offset=tiles::offset(x,y);
                let changed=t.work.tile(key).map_or_else(||range.iter().any(|p|*p!=t.empty),|page|&page.pixels()[offset..offset+range.len()]!=range);
                if changed{
                    t.mark(key)?;
                    t.work.row_mut_with(x,y,t.doc.width,t.empty)[..range.len()].copy_from_slice(range)
                }
                x=stop;
            }
        }
        Ok(())
    }
}
