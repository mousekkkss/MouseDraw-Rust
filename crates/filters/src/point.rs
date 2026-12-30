use crate::{Op,Recipe};
use mousedraw_tone::{luma,word,Automatic,Histogram,Levels,MAX,BINS};
use mousedraw_canvas::{Color,Tiles,Selection,EDGE,SIDE};
use mousedraw_workset::Context;

pub(crate) enum Point {
    Grade(crate::grade::Shader),
    Adjustment(mousedraw_tone::Program),
    Levels(Levels),
    Desaturate,
    Table(Vec<u16>),
    Shift(Vec<f64>),
    Color{code:u16,parameters:[f64;3],fg:[f64;3],bg:[f64;3],rotation:[f64;2]},
}
fn histogram(image:&Tiles,size:[u32;2],selection:Option<&Selection>,ctx:&Context,mut add:impl FnMut(Color,u16))->Result<(),String>{
    for ([col,row],page) in image.iter(){
        ctx.checkpoint()?;
        let x=col*EDGE;let y=row*EDGE;
        let w=(size[0]-x).min(EDGE) as usize;
        for (j,line) in page.pixels().chunks_exact(SIDE).take((size[1]-y).min(EDGE) as usize).enumerate(){
            let mask=selection.map(|s|s.row(x,y+j as u32));
            for (i,&p) in line[..w].iter().enumerate(){
                if p[3]>0{add(p,mask.map_or(65535,|m|m[i]))}
            }
        }
    }
    Ok(())
}
fn curve(v:f64,p:[f64;3])->f64{
    let y=[0.,p[0],p[1],p[2],255.];
    let i=((v/64.) as usize).min(3);
    let dist=if i==3{63.}else{64.};
    let t=(v-64.*i as f64)/dist;
    let rise=(y[i+1]-y[i.saturating_sub(1)])*0.5;
    let fall=(y[(i+2).min(4)]-y[i])*0.5;
    let d=y[i+1]-y[i];
    y[i]+t*(rise+t*(3.*d-2.*rise-fall+t*(rise+fall-2.*d)))
}
impl Point{
    pub fn prepare(op:&Op,image:&Tiles,size:[u32;2],mask:Option<&Selection>,ctx:&Context)->Result<Self,String>{
        match op{
            Op::Liquify(_)|Op::Develop(_)|Op::Gallery(_)|Op::Matting(_)=>Err("此效果需要邻域计算".into()),
            Op::Grade(g)=>Ok(Self::Grade(crate::grade::Shader::new(g))),
            Op::Tone(a)=>Ok(Self::Adjustment(mousedraw_tone::Program::compile(a.clone())?)),
            Op::Filter(r)=>Self::filter(r,image,size,ctx),
            Op::Automatic(Automatic::Desaturate)=>Ok(Self::Desaturate),
            Op::Automatic(mode)=>{
                let mut h=Histogram::default();
                histogram(image,size,mask,ctx,|p,s|h.add(p,s))?;
                Ok(Self::Levels(h.levels(*mode)?))
            }
        }
    }
    fn filter(r:&Recipe,image:&Tiles,size:[u32;2],ctx:&Context)->Result<Self,String>{
        let [a,b,c]=[0,1,2].map(|i|r.value(i));
        if matches!(r.code,16|17){
            let mut bins=vec![0f64;BINS];
            let mut count=0.;
            let mut low=65535usize;let mut high=0;
            histogram(image,size,None,ctx,|p,_|{
                let k=word(luma(p)) as usize;
                bins[k]+=1.;count+=1.;
                low=low.min(k);high=high.max(k)
            })?;
            let mut cumulative=0.;
            for (i,v) in bins.iter_mut().enumerate(){
                cumulative+=*v;
                *v=if low>=high{i as f64}else if r.code==16{
                    (i as f64-low as f64)*MAX/(high-low) as f64
                }else{MAX*cumulative/count};
            }
            return Ok(Self::Shift(bins))
        }
        if matches!(r.code,1|3|4|6|11|12){
            let k=1.01*(100.+b)/(101.-b);
            let gain=a.exp2();
            let out_min=r.value(3);
            let out_span=r.value(4)-out_min;
            let levels_span=(c-a).max(1./257.);
            let lut=(0..BINS).map(|index|{
                let x=index as f64/257.;
                word(257.*match r.code{
                    1=>(x-128.)*k+128.+2.55*a,
                    3=>out_min+out_span*((x-a)/levels_span).clamp(0.,1.).powf(b.recip()),
                    4=>curve(x,[a,b,c]),
                    6=>255.*(x/255.*gain+b*0.01).clamp(0.,1.).powf(c.recip()),
                    11=>255.-x,
                    12=>(x*(a-1.)/255.).round()*255./(a-1.),
                    _=>unreachable!()
                })
            }).collect();
            return Ok(Self::Table(lut))
        }
        if !(1..=17).contains(&r.code){return Err("该滤镜没有可用的 16 位计算路径".into())}
        let (sine,cosine)=a.to_radians().sin_cos();
        Ok(Self::Color{code:r.code,parameters:[a,b,c],fg:r.fg.map(|v|v as f64*257.),bg:r.bg.map(|v|v as f64*257.),rotation:[cosine,sine]})
    }
    #[inline]
    pub fn apply(&self,mut p:Color,x:u32,y:u32)->Color{
        if p[3]==0{return p}
        match self{
            Self::Grade(shader)=>shader.apply(p),
            Self::Adjustment(program)=>program.apply(p,x,y),
            Self::Desaturate=>mousedraw_tone::desaturate(p),
            Self::Levels(l)=>l.apply(p),
            Self::Table(t)=>{for c in &mut p[..3]{*c=t[*c as usize]}p}
            Self::Shift(t)=>{
                let y=luma(p);
                let delta=t[word(y) as usize]-y;
                for c in &mut p[..3]{*c=word(*c as f64+delta)}
                p
            }
            Self::Color{code,parameters,fg,bg,rotation}=>{
                let [a,b,c]=*parameters;
                let [r,g,z,alpha]=p.map(f64::from);
                let l=luma(p);let y=l/MAX;
                let rgb=[r,g,z];
                let out=match *code{
                    2=>{
                        let [co,si]=*rotation;
                        let chroma=[0.168*r+0.330*g-0.498*z, -0.328*r+0.035*g+0.293*z,1.25*r-1.05*g-0.203*z];
                        std::array::from_fn(|i|{
                            let diff=(rgb[i]-l)*co+chroma[i]*si;
                            (l+diff*(1.+b*0.01))*(1.-c.abs()*0.01)+c.max(0.)*655.35
                        })
                    }
                    5=>[r+a*257.,g+b*257.,z+c*257.],
                    7=>[r+(0.72*a+0.22*b)*257.,g-0.7*b*257.,z+(0.22*b-0.78*a)*257.],
                    8=>{
                        let range=r.max(g).max(z)-r.min(g).min(z);
                        let k=1.+(a*(1.-range/MAX)+b)*0.01;
                        rgb.map(|v|l+k*(v-l))
                    }
                    9=>{
                        let shift=(a*(1.-y).powi(2)-b*y*y)*257.;
                        rgb.map(|v|v+shift)
                    }
                    10=>[(a*r+b*g+c*z)*0.01;3],
                    13=>[if l>=a*257.{MAX}else{0.};3],
                    14|15=>{
                        let ramp=if *code==15{[l*1.21,l*1.06,l*0.8]}
                            else{std::array::from_fn(|i|fg[i]+y*(bg[i]-fg[i]))};
                        std::array::from_fn(|i|rgb[i]+(ramp[i]-rgb[i])*(a*0.01))
                    }
                    _=>unreachable!()
                };
                [word(out[0]),word(out[1]),word(out[2]),alpha as u16]
            }
        }
    }
}
