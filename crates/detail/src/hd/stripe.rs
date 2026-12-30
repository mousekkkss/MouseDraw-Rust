use super::*;

#[derive(Default)]
pub(super) struct Offsets{
    rows:Vec<f32>,
    cols:Vec<f32>,
}
impl Offsets{
    #[inline]
    pub fn correct(&self,x:usize,y:usize,p:&mut Rgba){
        if self.rows.is_empty()||p[3]==0.{return;}
        let d=self.rows[y]+self.cols[x];
        if d!=0.{
            let amount=d*ease(0.,0.75,p[3]);
            for v in &mut p[..3]{*v=unit(*v-amount);}
        }
    }
}
#[derive(Clone,Copy,Default)]
struct Sample{sum:f64,abs:f64,weight:f64}
impl Sample{
    #[inline]
    fn add(&mut self,p:Rgba,a:Rgba,b:Rgba){
        if p[3].min(a[3]).min(b[3])<0.76{return;}
        let left=luma(a);let right=luma(b);
        let diff=luma(p)-(left+right)*0.5;
        if diff.abs()>0.102||(left-right).abs()>0.084{return;}
        // Downweight colour boundaries even when two strokes happen to
        // have the same luminance. A neutral row offset has low chroma.
        let mut chroma=0f32;
        for c in 0..3{
            chroma=chroma.max((p[c]-0.5*(a[c]+b[c])-diff).abs());
        }
        let quiet=(1.-ease(0.02,0.065,chroma))*(1.-ease(0.03,0.084,(left-right).abs()));
        let mass=quiet as f64;
        self.sum+=diff as f64*mass;
        self.abs+=diff.abs()as f64*mass;
        self.weight+=mass;
    }
}
fn offsets(values:Vec<Sample>,length:usize,strength:f32)->Vec<f32>{
    let rows=values.into_iter().map(|sample|{
        if length<8||sample.weight<length as f64*0.2||sample.abs<sample.weight*0.00028{return 0.;}
        let ratio=sample.sum.abs()/(sample.abs+0.00012*sample.weight);
        (sample.sum/sample.weight).clamp(-0.065,0.065)as f32*ease(0.2,0.8,ratio as f32)
    }).collect::<Vec<_>>();
    let mut result=vec![0.;rows.len()];
    for (i,s) in rows.windows(3).enumerate(){
        let v=s[1];
        if v==0.{continue;}
        let opposite=-(s[0]+s[2])/(2.*v);
        let dominant=s[0].abs().max(s[2].abs());
        let isolated=if dominant>v.abs()*1.7&&s[0]*s[2]<=0.{0.}else{1.};
        result[i+1]=strength*v*isolated/(1.+unit(opposite));
    }
    result
}
fn scan(plane:&Plane,y:u32,row:&mut [Rgba]){
    let mut at=0usize;
    while at<row.len(){
        let input=plane.pixels.row(at as u32,y,row.len()as u32);
        for (p,&src) in row[at..].iter_mut().zip(input){*p=linear(src);}
        at+=input.len();
    }
}
pub(super) fn estimate(plane:&Plane,mode:Stripe,ctx:&Context)->Result<Offsets>{
    let strength=match mode{Stripe::Off=>return Ok(Offsets::default()),Stripe::Light=>0.42,Stripe::Standard=>0.74,Stripe::Strong=>0.98};
    let [width,height]=plane.size().map(|n|n as usize);
    let mut rows=buffer(height,Sample::default())?;
    let mut cols=buffer(width,Sample::default())?;
    let mut a=buffer(width,[0.;4])?;
    let mut b=a.clone();let mut c=a.clone();
    scan(plane,0,&mut b);
    for y in 0..height{
        pulse(ctx,y)?;
        if y+1<height{scan(plane,(y+1)as u32,&mut c);}
        if y>0&&y+1<height{
            for x in 0..width{rows[y].add(b[x],a[x],c[x]);}
        }
        for (i,span) in b.windows(3).enumerate(){cols[i+1].add(span[1],span[0],span[2]);}
        std::mem::swap(&mut a,&mut b);std::mem::swap(&mut b,&mut c);
    }
    Ok(Offsets{rows:offsets(rows,width,strength),cols:offsets(cols,height,strength)})
}
