//! Art materials derive grain and lighting from the canvas coordinates and
//! numerical seeds. There is no sampled paint preset or paper texture.
use super::*;
use std::f64::consts::{TAU,FRAC_PI_4};
pub(super) fn random(x:i64,y:i64,seed:u32)->f64{
    let a=(x as u32).wrapping_mul(0x9E3779B9);
    let b=(y as u32).wrapping_mul(0x85EBCA77);
    let mut h=a^b.rotate_left(15)^seed.wrapping_mul(0xCA01F9DD);
    h=(h^(h>>16)).wrapping_mul(0x7FEB352D);
    h=(h^(h>>15)).wrapping_mul(0x846CA68B);
    (h^(h>>16)) as f64/4294967296.
}
pub(super) fn ease(x:f64)->f64{let k=x.clamp(0.,1.);k*k*(3.-2.*k)}
pub(super) fn noise(x:f64,y:f64,k:u32)->f64{
    let i=x.floor() as i64;let j=y.floor() as i64;
    let u=ease(x-x.floor());let v=ease(y-y.floor());
    let line=|j|random(i,j,k)*(1.-u)+u*random(i+1,j,k);
    line(j)*(1.-v)+v*line(j+1)
}
fn pigment(p:Color)->[f64;3]{[p[0],p[1],p[2]].map(|v|v as f64/MAX)}
fn poster(x:f64,n:f64)->f64{let steps=(n-1.).max(1.);(x*steps).round()/steps}
fn relief(x:f64,y:f64,kind:u16)->f64{
    match kind{
        0=>{
            let stagger=if ((y/8.).floor() as i64)&1!=0{8.}else{0.};
            let u=(x+stagger).rem_euclid(16.);let v=y.rem_euclid(8.);
            ease(u.min(16.-u).min(v).min(8.-v))*0.85+0.15*noise(x,y,88)
        }
        1=>0.5+0.17*((1.7*x).sin()+(1.9*y).cos())+0.16*(noise(x,y,11)-0.5),
        2=>0.5+0.14*((x*TAU/3.).cos()*(y*TAU/4.).sin())+0.08*((x+y)*2.3).cos()+0.18*(noise(x,y,27)-0.5),
        _=>0.7*noise(x*0.75,y*0.75,52)+0.3*noise(x*0.13,y*0.13,54)
    }
}
fn grain(r:&Recipe,x:f64,y:f64)->f64{
    let scale=100./r.value(3);let x=x*scale;let y=y*scale;
    let (dy,dx)=((r.value(5)-2.)*FRAC_PI_4).sin_cos();
    let kind=r.value(2).round() as u16;
    let gradient=relief(x+dx,y+dy,kind)-relief(x-dx,y-dy,kind);
    gradient*r.value(4)*if r.value(6)>0.{-0.018}else{0.018}
}
/// A summed area of coverage, first moments and squared luminance on a
/// padded tile permits exact quadrant statistics independent of brush width.
fn quadrants(src:Input<'_>,r:usize,ctx:&Context)->Result<Tiles,String>{
    if r==0{return Ok(src.tex.clone())}
    let n=SIDE+2*r+1;
    let mut prefix=vec![[0f64;5];n*n];
    let mut out=Tiles::default();
    for (key,page) in src.tex.iter(){
        ctx.checkpoint()?;
        let [width,height]=valid(src.size,key);
        let x0=key[0] as i64*SIDE as i64-r as i64;let y0=key[1] as i64*SIDE as i64-r as i64;
        for j in 1..n{
            let mut row=[0f64;5];
            for i in 1..n{
                let p=src.near(x0+i as i64-1,y0+j as i64-1);
                let a=p[3] as f64/MAX;
                row[0]+=a;
                for k in 0..3{row[1+k]+=p[k] as f64*a}
                row[4]+=luma(p).powi(2)*a;
                let h=j*n+i;
                for k in 0..5{prefix[h][k]=prefix[h-n][k]+row[k]}
            }
        }
        let mut output=page.read_pixels().into_owned();
        for j in 0..height{for i in 0..width{
            let dst=&mut output[j*SIDE+i];if dst[3]==0{continue}
            let mut least=f64::INFINITY;
            for y in [j,j+r]{for x in [i,i+r]{
                let upper=y*n+x;let lower=upper+(r+1)*n;
                let sum=|k:usize|prefix[lower+r+1][k]+prefix[upper][k]-prefix[lower][k]-prefix[upper+r+1][k];
                let weight=sum(0);
                if weight<1e-9{continue}
                let mu=[1,2,3].map(|k|sum(k)/weight);
                let light=mu[0]*0.299+mu[1]*0.587+mu[2]*0.114;
                let deviation=(sum(4)/weight-light*light).max(0.);
                if deviation<least{least=deviation;*dst=rgb(mu,dst[3])}
            }}
        }}
        put(&mut out,key,output);
    }
    Ok(out)
}
fn surface(src:Input<'_>,r:&Recipe,scale:f64,ctx:&Context)->Result<Tiles,String>{
    let [a,b,c]=[0,1,2].map(|i|r.value(i));
    let k=r.code;
    let width=match k{
        102|103|111=>(1.+a)*scale,
        104=>a*scale*if c>=3.{0.4}else{0.22},
        105=>a*scale*0.27,
        109=>(15.-a)*0.33*scale,
        _=>0.
    };
    let q=quadrants(src,width.round() as usize,ctx)?;
    let amount=match k{
        101=>b*0.45*scale/c,
        105=>c*0.35*scale,106=>c*0.42*scale,
        107|110=>a*0.24*scale,
        _=>0.
    };
    let filtered=if amount>0.{blur::smooth(Input{tex:&q,size:src.size},[amount;2],false,true,ctx)?}else{q};
    let sample=Input{tex:&filtered,size:src.size};
    let front=r.fg.map(|v|v as f64/255.);let back=r.bg.map(|v|v as f64/255.);
    src.map(Domain::Image,ctx,|x,y,original|{
        if original[3]==0{return original}
        let pixel=sample.at(x,y);
        let u=x as f64;let v=y as f64;
        let value=luma(pixel)/MAX;
        let base=pigment(pixel);
        let raw=pigment(original);
        let rad=if k==106{(0.1*b*scale).max(1.)}else{1.};
        let gradient=|dx,dy|luma(sample.read(u+dx,v+dy))/MAX;
        let dx=gradient(rad,0.)-gradient(-rad,0.);let dy=gradient(0.,rad)-gradient(0.,-rad);
        let edge=0.5*dx.hypot(dy);
        let grain0=random(x as i64,y as i64,177)-0.5;
        let out:[f64;3]=match k{
            100=>{
                let size=(a*scale).max(0.5);
                let hatch=noise((u+v)/size,(v-u)/size*0.18,36).max(noise((v-u)/size,(u+v)*0.07,37)*ease((0.7-value)*2.));
                let cover=((1.-value)*(0.35+0.085*b)+3.*edge+0.8*hatch-0.55).clamp(0.,1.);
                std::array::from_fn(|i|back[i]*(0.65+c*0.014)*(1.-cover)+cover*(front[i]+0.88*base[i]*(1.-front[i])))
            }
            101=>base.map(|v|poster(v*poster(value,a)/value.max(1e-6),2.*a)),
            102|103=>{
                let texture=grain0*(0.02+(c-1.)*0.05);
                base.map(|n|{
                    let stipple=poster(n,3.+b)*0.6+n*0.4+texture;
                    if k==102{stipple}else{((stipple-0.5)*1.3+0.45).max(0.).powf(1.15)*(1.-0.6*(2.5*edge).min(1.))}
                })
            }
            104=>{
                let transfer=if c==4.{0.15}else if c==3.{0.85}else{0.45};
                let grit=(noise(u*0.5,v*0.5,41)-0.45).max(0.);
                std::array::from_fn(|i|{
                    let n=base[i]+(raw[i]-base[i])*b*transfer/20.;
                    match c.round() as usize{1=>n+0.35*grit,2=>n*(1.-grit*0.7),5=>n+edge*ease((grain0-0.25)*4.),_=>n}
                })
            }
            105=>base.map(|n|0.5*(n+poster(n,2.+3.*b))),
            106=>{
                let gain=(0.45+0.09*b)*8.;
                let specular=((1.+gain*(dx-dy))/(1.+gain*gain*(dx*dx+dy*dy)).sqrt()).clamp(0.,1.);
                let l=a*0.05*(specular.powi(8)-0.5)*(edge*8.).min(1.);
                std::array::from_fn(|i|raw[i]*(1.-0.006*a)+l)
            }
            107=>base.map(|n|poster(n,c+2.)*(1.-(0.55+0.045*b)*ease((edge*(1.+0.3*b)-0.015)/0.045))),
            108|110=>{
                let emboss=grain(r,u,v);
                if k==108{
                    let hatch=noise(u*0.31+v*0.31,(v-u)/(1.+a),41);
                    base.map(|n|n+emboss+(hatch-0.5)*a*0.012*(1.+b*0.05))
                }else{std::array::from_fn(|i|raw[i]+(base[i]-raw[i])*b/40.+emboss)}
            }
            109=>{
                let pigment=(noise(u/3.,v/3.,71)-0.5)*(c-1.)*0.04;
                base.map(|n|((1.2*n-0.2*value)*(1.-0.6*(edge*(3.+0.8*b)).min(1.))+pigment).max(0.).powf(1.1+0.06*b))
            }
            111=>{
                let step=1.5+0.5*c;
                let sponge=ease((noise(u/step,v/step,61)-0.58)/0.17);
                base.map(|n|((n-0.5)*(1.+0.024*b)+0.5).clamp(0.,1.)*(1.-0.016*b*sponge))
            }
            _=>unreachable!()
        };
        rgb(out.map(|v|v*MAX),original[3])
    })
}
fn oil(src:Input<'_>,r:i64,levels:usize,ctx:&Context)->Result<Tiles,String>{
    let mut bins=vec![Sum::default();levels];
    src.map(Domain::Image,ctx,|x,y,p|{
        if p[3]==0{return p}
        bins.fill(Sum::default());
        for j in y as i64-r..=y as i64+r{for i in x as i64-r..=x as i64+r{
            let q=src.near(i,j);
            let idx=((luma(q)*levels as f64/65536.) as usize).min(levels-1);
            bins[idx].add(q,1.);
        }}
        let strongest=bins.iter().max_by(|a,b|a.v[3].total_cmp(&b.v[3])).unwrap();
        let mut q=strongest.result(p);q[3]=p[3];q
    })
}
pub(super) fn execute(src:Input<'_>,r:&Recipe,scale:f64,ctx:&Context)->Result<Tiles,String>{
    let [a,b,c,d]=[0,1,2,3].map(|i|r.value(i));
    match r.code{
        100..=111=>surface(src,r,scale,ctx),
        112=>oil(src,(a*scale).round().max(1.) as i64,b.round() as usize,ctx),
        113=>{
            let soft=blur::smooth(src,[a*scale;2],true,true,ctx)?;
            let smooth=Input{tex:&soft,size:src.size};
            src.map(Domain::Image,ctx,|x,y,p|{
                if p[3]==0{return p}
                let amount=b*scale*2.;
                let dx=amount*(random(x as i64,y as i64,51)-0.5);let dy=amount*(random(x as i64,y as i64,52)-0.5);
                let mut q=smooth.sample(x as f64+dx,y as f64+dy);q[3]=p[3];q
            })
        }
        114=>src.map(Domain::Image,ctx,|x,y,p|{
            let pitch=(b*0.25*scale).max(1.);
            let v=noise(x as f64/pitch,y as f64/pitch,287);
            let n=(v-0.5)*a*0.01;
            rgb(pigment(p).map(|c|MAX*(c+n*(1.-(c-0.5).abs()))),p[3])
        }),
        115=>src.map(Domain::Image,ctx,|x,y,p|{
            let (s,c)=a.to_radians().sin_cos();
            let light=luma(src.read(x as f64-c*b*scale,y as f64-s*b*scale))-luma(src.read(x as f64+c*b*scale,y as f64+s*b*scale));
            rgb(pigment(p).map(|n|n*MAX+light*0.8),p[3])
        }),
        116=>quadrants(src,((a*scale).round() as usize).clamp(1,10),ctx),
        117=>{
            let soft=blur::smooth(src,[b*scale;2],false,true,ctx)?;
            let blend_type=match a.round() as usize{0=>Blend::Screen,1=>Blend::Overlay,_=>Blend::SoftLight};
            src.map(Domain::Image,ctx,|x,y,p|{
                if p[3]==0{return p}
                let q=soft.pixel(x,y);
                let highlight=rgb(pigment(q).map(|n|n*MAX*c*0.01),65535);
                let mut mixed=blend(p,highlight,word(655.35*d),blend_type);mixed[3]=p[3];mixed
            })
        }
        _=>unreachable!()
    }
}
