//! Bounded neighbourhood fields. Translation moves the sampling window
//! instead of expanding the halo by the full shadow distance.
use super::*;

pub(super) struct Field{
    pub pitch:usize,pub height:usize,pub data:Vec<f32>,pub origin:[i32;2],pub pad:usize,
}
fn edt(line:&mut[f32],at:&mut[usize],edge:&mut[f64],out:&mut[f32]){
    let mut last=0;
    at[0]=0;edge[0]=f64::NEG_INFINITY;
    for i in 1..line.len(){
        let sep=loop{
            let j=at[last];
            let q=((line[i]as f64-line[j]as f64)/(i-j)as f64+(i+j)as f64)*0.5;
            if q>edge[last]||last==0{break q}
            last-=1;
        };
        last+=1;edge[last]=sep;at[last]=i;
    }
    let mut k=0;
    for (i,target) in out.iter_mut().take(line.len()).enumerate(){
        while k<last&&edge[k+1]<i as f64{k+=1}
        let d=i.abs_diff(at[k])as f32;*target=line[at[k]]+d*d;
    }
    line.copy_from_slice(&out[..line.len()])
}
fn box_line(src:&[f32],dst:&mut[f32],n:usize,stride:usize,radius:f64){
    let k=radius.floor()as isize;let t=radius-k as f64;
    let get=|i:isize|src[(i.clamp(0,n as isize-1)as usize)*stride]as f64;
    let mut sum=(k+1)as f64*get(0);
    for j in 1..=k{sum+=get(j)}
    let factor=1./(radius*2.+1.);
    for i in 0..n{
        let j=i as isize;
        let hi=get(j+k+1);
        let value=(sum+t*(get(j-k-1)+hi))*factor;
        dst[i*stride]=value as f32;
        sum+=hi-get(j-k)
    }
}
impl Field{
    pub fn read(source:&dyn Pixels,r:Rect,pad:usize,shift:[i32;2],full:bool,light:bool)->Self{
        let [w,h]=source.size().map(|v|v as i32);
        let [x,y]=[r.x as i32-pad as i32-shift[0],r.y as i32-pad as i32-shift[1]];
        let pitch=r.width as usize+pad*2;let height=r.height as usize+pad*2;
        let blank=if light{1.}else{0.};
        let mut data=vec![blank;pitch*height];
        let left=x.max(0);let right=(x+pitch as i32).min(w);
        if right>left{
            let count=(right-left)as usize;
            let mut pixels=vec![CLEAR;count];
            for j in y.max(0)..(y+height as i32).min(h){
                let begin=(j-y)as usize*pitch+(left-x)as usize;
                let line=&mut data[begin..begin+count];
                if full&&!light{line.fill(1.);continue}
                source.read(left as u32,j as u32,&mut pixels);
                for (to,&p) in line.iter_mut().zip(&pixels){
                    let a=norm(p[3]);
                    *to=if light{(1.-a*(1.-luma(p)/MAX))as f32}else{a as f32};
                }
            }
        }
        Self{pitch,height,data,origin:[x,y],pad}
    }
    pub fn index(&self,x:usize,y:usize)->usize{(y+self.pad)*self.pitch+x+self.pad}
    pub fn at(&self,x:usize,y:usize)->f64{self.data[self.index(x,y)]as f64}
    pub fn center(&self,r:Rect)->Vec<f32>{
        let mut out=Vec::with_capacity(r.len());
        for y in 0..r.height as usize{
            let i=self.index(0,y);out.extend_from_slice(&self.data[i..i+r.width as usize]);
        }
        out
    }
    /// Two signed halves of the Euclidean distance. Partial boundary
    /// coverage supplies a subpixel offset, independent of tile placement.
    /// Fractional paint opacity inside an object is independent of the
    /// geometry of its edge. Compare to the local peak before thresholding.
    pub fn boundary(&mut self){
        if !self.data.iter().any(|&v|v>0.&&v<1.){return}
        let original=self.data.clone();
        for y in 1..self.height-1{
            let begin=y*self.pitch+1;
            for i in begin..begin+self.pitch-2{
                let value=original[i];
                if value>0.&&value<1.{
                    let mut peak=value;
                    for j in [i-self.pitch,i,i+self.pitch]{
                        peak=peak.max(original[j-1]).max(original[j]).max(original[j+1]);
                    }
                    self.data[i]=value/peak;
                }
            }
        }
    }
    pub fn distance(&mut self){
        let w=self.pitch;let h=self.height;
        let input=&self.data;
        let mut map=vec![0f32;input.len()];
        let mut output=vec![0f32;input.len()];
        let mut at=vec![0;w];let mut edge=vec![0.;w];let mut line=vec![0f32;w];
        for occupied in [true,false]{
            for x in 0..w{
                let mut distance=8192f32;
                for y in 0..h{
                    let i=y*w+x;
                    distance=if (input[i]>=0.5)==occupied{0.}else{distance+1.};
                    map[i]=distance*distance;
                }
                distance=8192.;
                for y in (0..h).rev(){
                    let i=y*w+x;
                    distance=if (input[i]>=0.5)==occupied{0.}else{distance+1.};
                    map[i]=map[i].min(distance*distance)
                }
            }
            for row in map.chunks_exact_mut(w){edt(row,&mut at,&mut edge,&mut line);}
            for (i,&d) in map.iter().enumerate(){
                let a=input[i];
                if (a>=0.5)==occupied{continue}
                let sign=if occupied{-1.}else{1.};
                output[i]=if a>0.&&a<1.&&d<=2.{a-0.5}else{sign*(d.sqrt()-0.5)};
            }
        }
        self.data=output;
    }
    pub fn soften(&mut self,size:f64){
        if size<0.01{return}
        let w=self.pitch;let h=self.height;
        let mut tmp=vec![0.;self.data.len()];
        let radius=size/3.;
        for _ in 0..3{
            for y in 0..h{box_line(&self.data[y*w..],&mut tmp[y*w..],w,1,radius);}
            for x in 0..w{box_line(&tmp[x..],&mut self.data[x..],h,w,radius);}
        }
    }
    pub fn shadow(source:&dyn Pixels,r:Rect,p:&Step,angle:f64,full:bool,reverse:bool)->Vec<f32>{
        let (s,c)=angle.sin_cos();
        let offset=if reverse{-p.distance}else{p.distance};
        let shift=[(-c*offset).round()as i32,(s*offset).round()as i32];
        let mut mask=Self::read(source,r,p.size.ceil()as usize+4,shift,full,false);
        let inner=matches!(p.kind,Kind::InnerShadow|Kind::InnerGlow);
        let reach=p.size*p.spread;
        if reach>0.1||p.precise{
            mask.boundary();mask.distance();
            for v in &mut mask.data{
                let d=(if inner{-*v}else{*v})as f64+reach;
                *v=if p.precise{
                    let f=unit(1.+d/(p.size-reach).max(0.5));(f*f*(3.-2.*f))as f32
                }else{unit(d+0.5)as f32}
            }
        }else if inner{for a in &mut mask.data{*a=1.-*a;}}
        if !p.precise{mask.soften(p.size-reach)}
        let mut data=mask.center(r);
        if matches!(p.kind,Kind::InnerGlow|Kind::OuterGlow){
            let center=p.kind==Kind::InnerGlow&&p.source==Source::Center;
            let factor=(if p.precise{0.5}else{0.925})/p.range;
            for a in &mut data{let f=unit(*a as f64*factor)as f32;*a=if center{1.-f}else{f};}
        }
        data
    }
    pub fn sobel(&self,x:usize,y:usize)->f64{
        let mid=self.index(x,y);
        let d=self.pad;let j=d*self.pitch;
        let sample=|at:usize|self.data[at]as f64;
        let left=mid-d;let right=mid+d;
        let hor=|i:usize|sample(i+d)-sample(i-d);
        let ver=|i:usize|sample(i+j)-sample(i-j);
        let dx=hor(mid-j)+2.*hor(mid)+hor(mid+j);
        let dy=ver(left)+2.*ver(mid)+ver(right);
        dx.hypot(dy)*0.25
    }
}
