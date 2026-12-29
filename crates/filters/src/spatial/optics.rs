use super::*;
use std::f64::consts::{TAU,PI};
fn light(v:[f64;3])->f64{0.2126*v[0]+0.7152*v[1]+0.0722*v[2]}
fn color(p:Color)->[f64;3]{[p[0],p[1],p[2]].map(|v|v as f64/MAX)}
fn ease(t:f64)->f64{let x=t.clamp(0.,1.);x*x*(3.-2.*x)}
fn warm(balance:f64)->[f64;3]{
    let t=0.5+balance*0.005;
    [0.45+0.55*t,0.69+0.03*t,1.-0.55*t]
}
pub(super) fn aperture(n:usize,sides:f64,angle:f64,roundness:f64)->Vec<[f64;2]>{
    let step=TAU/sides.max(3.);
    let knot=PI*(3.-5f64.sqrt());
    (0..n).map(|i|{
        let phi=i as f64*knot;
        let mut r=((i as f64+0.5)/n as f64).sqrt();
        if sides>=3.{
            let polygon=(0.5*step).cos()/((phi%step)-0.5*step).cos();
            r*=polygon+(1.-polygon)*roundness;
        }
        let (s,c)=(phi+angle.to_radians()).sin_cos();
        [r*c,r*s]
    }).collect()
}
fn lens(src:Input<'_>,r:&Recipe,scale:f64,ctx:&Context)->Result<Tiles,String>{
    let [a,b,c,d,e,f,g,h]=[0,1,2,3,4,5,6,7].map(|i|r.value(i));
    let (sides,angle,boost)=match r.code{50=>(b.round(),c,d),51=>(0.,g,h),52=>(0.,f,g),_=>(0.,0.,e)};
    let pattern=aperture(48,sides,angle,0.);
    let (s,k)=angle.to_radians().sin_cos();
    let [w,h]=src.size.map(f64::from);
    let span=w.min(h);
    let max_radius=if r.code==53{a.max(b).max(c).max(d)}else{a};
    src.map(Domain::Halo((max_radius*scale).ceil() as u32+1),ctx,|x,y,p|{
        let x=x as f64;let y=y as f64;
        let u=(x+0.5)/w;let v=(y+0.5)/h;
        let radius=scale*match r.code{
            50=>a,
            53=>(a+(b-a)*u)*(1.-v)+(c+(d-c)*u)*v,
            _=>{
                let dx=(100.*u-b)*w/span;let dy=(100.*v-c)*h/span;
                let normal=(dy*k-dx*s).abs();
                let offset=if r.code==51{normal.hypot((dx*k+dy*s)/f)}else{normal};
                a*ease((offset-d)/e)
            }
        };
        if radius<0.2{return p}
        let mut sum=Sum::default();let mut alpha=0.;
        for &[dx,dy] in &pattern{
            let sample=src.sample(x+dx*radius,y+dy*radius);
            let intensity=light(color(sample));
            sum.add(sample,1.+boost*0.05*intensity.powi(5));alpha+=sample[3] as f64
        }
        let mut out=sum.result(CLEAR);out[3]=word(alpha/pattern.len() as f64);out
    })
}
fn trajectory(src:Input<'_>,r:&Recipe,scale:f64,ctx:&Context)->Result<Tiles,String>{
    let [length,angle,bend,bias]=[0,1,2,3].map(|i|r.value(i));
    let (sin,cos)=angle.to_radians().sin_cos();
    let taps:Vec<[f64;2]>=(0..=40).map(|i|{
        let t=i as f64*0.025-0.5-bias*0.005;
        let along=t*length*scale;let normal=along*t*0.02*bend;
        [along*cos-normal*sin,along*sin+normal*cos]
    }).collect();
    let reach=taps.iter().fold(0f64,|m,v|m.max(v[0].abs()).max(v[1].abs()));
    src.map(Domain::Halo(reach.ceil() as u32+1),ctx,|x,y,p|{
        let mut sum=Sum::default();for &[u,v] in &taps{src.gather(x as f64+u,y as f64+v,1.,&mut sum)}sum.result(p)
    })
}
fn light_samples(r:&Recipe,scale:f64)->Vec<[f64;3]>{
    let [a,b,c,d,f]=[0,1,2,3,5].map(|i|r.value(i));
    match r.code{
        57=>(0..48).map(|i|{let t=i as f64/47.;[t*d*0.01,0.,(-t*f*0.035).exp()]}).collect(),
        59|60=>{
            let star=r.code==59;let count=if star{8}else{24};
            let groups=if star{b.round() as usize}else{1};
            let mut points=Vec::with_capacity(groups*count*2);
            for j in 0..groups{
                let (sin,cos)=if star{c+180.*j as f64/groups as f64}else{b}.to_radians().sin_cos();
                for k in 1..=count{
                    let t=k as f64/count as f64;
                    let weight=1.-t*if star{0.86}else{0.92};
                    for length in [a,-a]{points.push([cos*length*t*t*scale,sin*length*t*t*scale,weight])}
                }
            }
            points
        }
        61=>(0..40).map(|i|{
            let n=i as f64;let (sin,cos)=(n*PI*(3.-5f64.sqrt())).sin_cos();let shift=a*scale*(0.1+n/40.);
            [cos*shift,sin*shift,1.]
        }).collect(),
        _=>Vec::new()
    }
}
pub(super) fn execute(src:Input<'_>,r:&Recipe,scale:f64,ctx:&Context)->Result<Tiles,String>{
    if r.code<=53{return lens(src,r,scale,ctx)}
    if r.code==54{return trajectory(src,r,scale,ctx)}
    let [a,b,c,d,e,f,g]=[0,1,2,3,4,5,6].map(|i|r.value(i));
    let [w,h]=src.size.map(f64::from);let span=w.min(h);
    let ox=w*0.01*a-0.5;let oy=h*0.01*b-0.5;
    let [cx,cy]=src.center();
    let inside=|x:f64,y:f64|x>=-0.5&&y>=-0.5&&x<=w-0.5&&y<=h-0.5;
    let mask=if r.code==55{Domain::Full}else{Domain::Image};
    let exposure=warm(if r.code==60{e}else{f});
    let taps=light_samples(r,scale);
    let threshold=0.01*match r.code{57=>e,60=>c,61=>b,_=>d};
    src.map(mask,ctx,|x,y,p|{
        let x=x as f64;let y=y as f64;
        if matches!(r.code,55|56){
            let u=x+0.5-w*b*0.01;let v=y+0.5-h*c*0.01;
            let rr=(u*u+v*v)/(span*span);
            if r.code==55{
                let k=((100.+a*rr/(1.+rr))/d)-1.;
                let xx=x+k*u;let yy=y+k*v;
                return if inside(xx,yy){src.sample(xx,yy)}else{CLEAR}
            }
            let mut out=p;
            let t=a*scale*(1.+d*0.01*rr)/span;
            for (ch,side) in [(0,t),(2,-t)]{
                let q=src.sample(x+u*side,y+v*side);
                out[ch]=word(p[ch] as f64+(q[ch] as f64-p[ch] as f64)*q[3] as f64/MAX)
            }
            return out
        }
        if p[3]==0{return p}
        let nx=(x-ox)/span;let ny=(y-oy)/span;
        let mut base=color(p);
        let mut added=[0.;3];
        match r.code{
            58=>{
                let radius=nx.hypot(ny)*100./d;
                let halo=(-30.*radius*radius).exp()+0.26/(0.22+radius*radius)+0.4*(-190.*ny.abs()-3.*nx.abs()).exp();
                added=exposure.map(|v|v*halo*1.3);
                for j in 0..7{
                    let along=0.48+0.38*j as f64;
                    let dx=nx-(cx-ox)/span*along;let dy=ny-(cy-oy)/span*along;
                    let dis=dx.hypot(dy)/(0.025+0.012*(j%3) as f64+0.02*j as f64);
                    let weight=0.01*e*(0.15*(-2.*dis.powi(2)).exp()+0.14*(-19.*(dis-0.93).abs()).exp());
                    for (k,phi) in [0.3f64,1.8,3.6].into_iter().enumerate(){
                        added[k]+=weight*(0.56+0.42*(phi+1.7*j as f64).cos());
                    }
                }
                added=added.map(|v|v*c*0.01)
            }
            62=>{
                let start=(1.-g*0.01)*0.95;
                let t=1.-ease((100.*nx.hypot(ny)/c-start)/(1.-start));
                for k in 0..3{
                    base[k]*=1.-(1.-t)*e*0.01;
                    added[k]=t*0.01*d*exposure[k]*(0.15+base[k])
                }
            }
            _=>{
                for &[u,v,weight] in &taps{
                    let (xx,yy)=if r.code==57{(x+(ox-x)*u,y+(oy-y)*u)}else{(x+u,y+v)};
                    if !inside(xx,yy){continue}
                    let q=src.sample(xx,yy);let value=color(q);
                    let level=weight*q[3] as f64/MAX*ease((light(value)-threshold+0.08)/0.16);
                    for k in 0..3{added[k]+=value[k]*level}
                }
                let factors=match r.code{
                    57=>[0.028*c/48.;3],
                    59=>[0.03*e/(16.*b);3],
                    60=>exposure.map(|k|k*d*0.036/48.),
                    61=>{
                        let rolloff=(1.-light(base)).max(0.).powf(0.75)*c*0.023/40.;
                        [1.,1.-0.0088*d,1.-0.00975*d].map(|v|v*rolloff)
                    }
                    _=>unreachable!()
                };
                for k in 0..3{added[k]*=factors[k]}
            }
        }
        rgb(std::array::from_fn(|k|MAX*(1.-(1.-base[k])*(-added[k].max(0.)).exp())),p[3])
    })
}
