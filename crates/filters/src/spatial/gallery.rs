//! Lens, field, iris, tilt, path and spin blur share the same linear-light
//! integrator. A sparse prefiltered pyramid limits aliasing on wide apertures.
use super::*;
use super::field::Field;
use crate::{Gallery,Mode,Fidelity,NoiseType};
use std::sync::OnceLock;
type FloatPixel=[f32;4];
pub(crate) fn decode()->&'static [f32]{
    static TABLE:OnceLock<Vec<f32>>=OnceLock::new();
    TABLE.get_or_init(||(0..65536).map(|i|{
        let x=i as f64/MAX;
        if x<=0.04045{(x/12.92) as f32}else{((x+0.055)/1.055).powf(2.4) as f32}
    }).collect())
}
pub(crate) fn encode(x:f64)->f64{
    if x<0.0031308{12.92*x}else{1.055*x.powf(1./2.4)-0.055}
}
struct Level{
    size:Coord,stride:usize,pitch:f64,
    keys:BTreeSet<Coord>,starts:Vec<usize>,pixels:Vec<FloatPixel>
}
impl Level{
    fn empty(size:Coord,pitch:f64,keys:BTreeSet<Coord>)->Self{
        let [w,h]=size.map(|v|v.div_ceil(EDGE) as usize);
        let mut starts=vec![0;w*h];
        for (i,&[x,y]) in keys.iter().enumerate(){starts[y as usize*w+x as usize]=(i+1)*PIXELS}
        let pixels=vec![[0.;4];(keys.len()+1)*PIXELS];
        Self{size,stride:w,pitch,keys,starts,pixels}
    }
    fn start(&self,[x,y]:Coord)->usize{self.starts[y as usize*self.stride+x as usize]}
    fn source(src:Input<'_>,g:&Gallery,ctx:&Context)->Result<Self,String>{
        let mut level=Self::empty(src.size,1.,src.pages(Domain::Image));
        let lens=g.mode==Mode::Lens;
        let (light,color,lo,hi)=if lens{(g.lens.brightness,0.,g.lens.threshold,255.)}
            else if g.bokeh{(g.light,g.color,g.low,g.high)}else{(0.,0.,0.,0.)};
        let lut=decode();
        for (key,t) in src.tex.iter(){
            ctx.checkpoint()?;
            let base=level.start(key);
            for (out,p) in level.pixels[base..base+PIXELS].iter_mut().zip(t.rows().flatten()){
                if p[3]==0{continue}
                let mut rgb=[p[0],p[1],p[2]].map(|v|lut[v as usize]);
                if light>0.||color>0.{
                    let peak=p[0].max(p[1]).max(p[2]) as f64/257.;
                    let k=(1.+(peak-lo)*32./255.).clamp(0.,1.)*(1.+(hi-peak)*32./255.).clamp(0.,1.);
                    let l=0.2126*rgb[0]+0.7152*rgb[1]+0.0722*rgb[2];
                    let gain=(1.+16.*(light*0.01).powi(2)*k) as f32;
                    rgb=rgb.map(|v|(v+(v-l)*(color*0.02*k) as f32).max(0.)*gain)
                }
                let a=p[3] as f32/65535.;
                *out=[rgb[0]*a,rgb[1]*a,rgb[2]*a,a]
            }
        }
        Ok(level)
    }
    #[inline]
    fn at(&self,x:u32,y:u32)->FloatPixel{
        let start=self.start([x/EDGE,y/EDGE]);
        self.pixels[start+(y%EDGE) as usize*SIDE+(x%EDGE) as usize]
    }
    fn half(&self,ctx:&Context)->Result<Self,String>{
        let size=self.size.map(|n|n.div_ceil(2));
        let keys=self.keys.iter().map(|key|key.map(|v|v/2)).collect();
        let mut out=Self::empty(size,self.pitch*0.5,keys);
        for &key in &out.keys{
            ctx.checkpoint()?;
            let [width,height]=valid(size,key);
            let at=out.start(key);
            for y in 0..height{for x in 0..width{
                let i=(key[0]*EDGE+x as u32)*2;let j=(key[1]*EDGE+y as u32)*2;
                let r=(i+1).min(self.size[0]-1);let b=(j+1).min(self.size[1]-1);
                let a0=self.at(i,j);let a1=self.at(r,j);let a2=self.at(i,b);let a3=self.at(r,b);
                out.pixels[at+y*SIDE+x]=std::array::from_fn(|k|(a0[k]+a1[k]+a2[k]+a3[k])*0.25);
            }}
        }
        Ok(out)
    }
    #[inline]
    fn sample(&self,x:f64,y:f64)->FloatPixel{
        let u=((x+0.5)*self.pitch-0.5).clamp(0.,(self.size[0]-1) as f64);
        let v=((y+0.5)*self.pitch-0.5).clamp(0.,(self.size[1]-1) as f64);
        let i=u as u32;let j=v as u32;
        let ix=(i+1).min(self.size[0]-1);let iy=(j+1).min(self.size[1]-1);
        let dx=u.fract() as f32;let dy=v.fract() as f32;
        let a=self.at(i,j);let b=self.at(ix,j);let c=self.at(i,iy);let d=self.at(ix,iy);
        std::array::from_fn(|k|{
            let top=a[k]+dx*(b[k]-a[k]);let bottom=c[k]+dx*(d[k]-c[k]);
            top+dy*(bottom-top)
        })
    }
}
struct Tap{disk:[f64;2],weight:f64,t:f64,bend:f64,rotation:f64,spread:f64}
fn taps(g:&Gallery,field:&Field<'_>,draft:bool)->Vec<Tap>{
    let moving=field.max_motion>0.;
    let spin=field.max_angle>0.;
    let centered=g.centered&&!g.rear;
    let rear=moving&&g.rear;
    let strength=if spin||moving{g.strobe*0.01}else{0.};
    let continuous=if strength>=1.{0}else if draft{19}else if g.quality==Fidelity::High{127}else{53};
    let parts=if spin&&g.duration>0.{(g.duration*0.25).ceil().clamp(2.,if draft{3.}else{8.}) as usize}else{1};
    let flashes=if strength>0.{parts*usize::from(g.flashes)}else{0};
    let mut taps=Vec::new();
    for (count,strobed,power) in [(continuous,false,1.-strength),(flashes,true,strength)]{
        if count==0{continue}
        let disk=if g.mode==Mode::Lens{optics::aperture(count,g.lens.blades as f64,g.lens.rotation,g.lens.curvature*0.01)}
            else{optics::aperture(count,0.,0.,1.)};
        for i in 0..count{
            let time=if strobed{(i/parts) as f64/(g.flashes-1).max(1) as f64}else{(i as f64+0.5)/count as f64};
            let t=if centered{time-0.5}else{time};
            let weight=power/count as f64*if moving{1.-g.taper*0.01*time}else{1.};
            let spread=if strobed&&parts>1{((i%parts) as f64+0.5-parts as f64*0.5)/parts as f64*g.duration.to_radians()}else{0.};
            let bend=if centered{4.*t*t}else{4.*t*(1.-t)};
            // Use an odd stride coprime to the continuous sample counts.
            let index=if strobed{i}else{i*11%count};
            taps.push(Tap{disk:disk[index],weight:weight*if rear{0.48}else{1.},t,bend,rotation:time-0.5,spread});
        }
    }
    if rear{taps.push(Tap{disk:[0.;2],weight:0.52,t:0.,bend:0.,rotation:0.,spread:0.})}
    taps
}
fn noise(g:&Gallery,x:u32,y:u32,scale:f64,amount:f64,rgb:[f64;3])->[f64;3]{
    if !g.noise{return rgb}
    let n=match g.noise_type{NoiseType::Grain=>g.grain,NoiseType::Gaussian=>g.gaussian,NoiseType::Uniform=>g.uniform};
    let l=0.2126*rgb[0]+0.7152*rgb[1]+0.0722*rgb[2];
    let power=n.amount*0.01*amount*(1.-n.highlights*0.01*art::ease((l-0.5)*2.));
    let unit=((0.6+n.size*0.075)*scale).max(0.5);
    let draw=|k:u32|{
        let seed=g.seed.wrapping_add(17*k);
        let raw=art::random(i64::from(x),i64::from(y),seed);
        let q=match g.noise_type{
            NoiseType::Uniform=>raw-0.5,
            NoiseType::Gaussian=>{
                let phase=art::random(i64::from(x),i64::from(y),seed^0x2793)*std::f64::consts::TAU;
                0.25*(-2.*raw.max(1e-9).ln()).sqrt()*phase.cos()
            }
            NoiseType::Grain=>{
                let broad=art::noise(x as f64/unit,y as f64/unit,seed);
                (broad+(raw-broad)*n.roughness*0.01-0.5)*1.4
            }
        };
        q*power
    };
    let common=draw(0);
    std::array::from_fn(|k|rgb[k]+common+if n.color!=0.{(draw(k as u32+1)-common)*n.color*0.01}else{0.})
}
fn levels(g:&Gallery,max_radius:f64)->usize{
    if g.needs_depth(){return 1}
    ((max_radius*0.8).max(1.).log2().ceil() as usize).min(8)+1
}
fn domain(g:&Gallery,size:Coord)->Domain{
    let [r,turn,length]=field::limits(g,size);
    if turn>0.{return Domain::Full}
    let reach=6.*r+3.*length+3.;
    if reach>=size[0].max(size[1]) as f64{Domain::Full}else{Domain::Halo(reach.ceil() as u32)}
}
pub(crate) fn budget(g:&Gallery,size:Coord,count:u64,total:u64)->(u64,u64){
    if count==0{return (0,0)}
    let [radius,_,_]=field::limits(g,size);
    let mut scratch=0;
    let mut current=size;
    for _ in 0..levels(g,radius){
        let [w,h]=current.map(|n|u64::from(n.div_ceil(EDGE)));
        scratch+=((count.min(w*h)+1)*PIXELS as u64*16)+(w*h)*8;
        current=current.map(|n|n.div_ceil(2))
    }
    let pages=match domain(g,size){
        Domain::Full=>total,Domain::Image=>count,
        Domain::Halo(n)=>(count*(1+2*u64::from(n.div_ceil(EDGE))).pow(2)).min(total)
    };
    if g.enabled.contains(&Mode::Path){scratch+=4<<20}
    (pages,scratch)
}
pub(super) fn apply(src:Input<'_>,g:&Gallery,step:&Step,draft:bool,ctx:&Context)->Result<Tiles,String>{
    if src.tex.is_empty(){return Ok(Tiles::default())}
    let field=Field::new(g,src.size,step.depth.as_ref(),ctx)?;
    if field.max_radius==0.&&field.max_angle==0.&&field.max_motion==0.{return Ok(src.tex.clone())}
    let taps=taps(g,&field,draft);
    let count=levels(g,field.max_radius);
    let mut images=Vec::with_capacity(count);
    images.push(Level::source(src,g,ctx)?);
    for _ in 1..count{let half=images.last().unwrap().half(ctx)?;images.push(half)}
    let mip=1.7/(taps.len() as f64).sqrt();
    let scale=g.scale(src.size);
    let lens=g.needs_depth();
    let focal=g.lens.focus/255.;
    src.map(domain(g,src.size),ctx,|x,y,p|{
        let state=field.at(x,y);
        if state.amount<=0.{return p}
        let level=(state.radius*mip).max(1.).log2().min((count-1) as f64);
        let base=level as usize;let weight=level.fract();
        let [c,s,stretch]=state.stretch;let [vx,vy,bx,by]=state.motion;
        let mut sum=[0.;4];let mut total=0.;
        for (i,tap) in taps.iter().enumerate(){
            let dx=tap.disk[0]*state.radius;let dy=tap.disk[1]*state.radius;
            let off=stretch*(c*dx+s*dy);
            let mut u=x as f64+dx+c*off+vx*tap.t+bx*tap.bend;
            let mut v=y as f64+dy+s*off+vy*tap.t+by*tap.bend;
            if state.turn!=0.{
                let (sin,cos)=(state.turn*tap.rotation+tap.spread).sin_cos();
                let [a,b]=state.pivot;
                u+=(cos-1.)*a-sin*b;v+=(cos-1.)*b+sin*a;
            }
            let mut coverage=tap.weight;
            if lens{
                let sx=u.round().clamp(0.,(src.size[0]-1) as f64) as u32;
                let sy=v.round().clamp(0.,(src.size[1]-1) as f64) as u32;
                let z=field.measure(sx,sy);
                let dist=state.depth-z;
                if dist>0.005{coverage/=1.+16000.*dist*dist}
                else if dist< -0.005&&(z-focal).abs()<state.amount*0.5{coverage/=1.+2200.*dist*dist}
            }
            let next=base+usize::from(((i*37%taps.len()) as f64+0.5)<weight*taps.len() as f64);
            let sample=images[next].sample(u,v);
            for k in 0..4{sum[k]+=sample[k] as f64*coverage}
            total+=coverage
        }
        if total<=0.{return p}
        if sum[3]<=1e-14{return if p[3]==0{p}else{CLEAR}}
        let channels=std::array::from_fn(|i|encode(sum[i]/sum[3]));
        let grain=noise(g,x,y,scale,state.amount,channels);
        rgb(grain.map(|c|c*MAX),word(MAX*sum[3]/total))
    })
}
