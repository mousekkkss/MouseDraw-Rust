//! Recursive edge-preserving filters. Four sweeps use full floating-point
//! intermediate values. Run boundaries include missing and transparent pages.
use super::*;
use super::edge::Index;
fn beeps(line:&[(usize,Color)],plane:&mut [[f64;3]],lut:&[f64]){
    for reversed in [false,true]{
        for n in 1..line.len(){
            let (i,j)=if reversed{(line.len()-n-1,line.len()-n)}else{(n,n-1)};
            let (to,p)=line[i];let (from,q)=line[j];
            for c in 0..3{
                let diff=plane[from][c]-plane[to][c];
                let range=lut[word(diff.abs()) as usize];
                let previous=range*q[3] as f64;
                let weight=previous/(previous+(1.-range)*p[3] as f64);
                plane[to][c]+=diff*weight;
            }
        }
    }
}
fn bilateral(line:&[(usize,Color)],plane:&mut [[f64;3]],lut:&[f64],forward:&mut [[f64;4]]){
    for reversed in [false,true]{
        let mut sums=[0.;4];
        for step in 0..line.len(){
            let i=if reversed{line.len()-step-1}else{step};
            let (at,p)=line[i];
            let (retain,weight)=if step==0{(0.,p[3] as f64)}else{
                let q=line[if reversed{i+1}else{i-1}].1;
                let [dr,dg,db]=[0,1,2].map(|k|usize::from(p[k].abs_diff(q[k])));
                (lut[(dr+2*dg+db+2)/4],(1.-lut[0])*p[3] as f64)
            };
            for k in 0..3{sums[k]=sums[k]*retain+plane[at][k]*weight}
            sums[3]=sums[3]*retain+weight;
            if reversed{
                let norm=sums[3]+forward[i][3];
                plane[at]=std::array::from_fn(|k|(sums[k]+forward[i][k])/norm)
            }else{forward[i]=sums}
        }
    }
}
pub(super) fn recursive(src:Input<'_>,r:&Recipe,scale:f64,ctx:&Context)->Result<Tiles,String>{
    let index=Index::new(src);
    let mut plane=vec![[0.;3];index.len];
    index.each(src,ctx,|_,_,k,p|plane[k]=[p[0],p[1],p[2]].map(f64::from))?;
    let [a,b,c]=[0,1,2].map(|i|r.value(i));
    let lut:Vec<_>=(0..65536).map(|v|{
        let x=v as f64;
        if r.code==150{
            (-std::f64::consts::SQRT_2/(a*255.*scale)-x/(MAX*b)).exp()
        }else{
            let z=x/(257.*a);
            let g=if c>0.{1./(z*std::f64::consts::FRAC_PI_2).cosh()}else{(-0.5*z*z).exp()};
            (1.-b).powf(1./scale)*g
        }
    }).collect();
    let len=src.size[0].max(src.size[1]) as usize;
    let mut line:Vec<(usize,Color)>=Vec::with_capacity(len);
    let mut forward=vec![[0f64;4];if r.code==150{len}else{0}];
    let mut flush=|line:&mut Vec<(usize,Color)>|{
        if line.len()>1{
            if r.code==151{beeps(line,&mut plane,&lut)}
            else{bilateral(line,&mut plane,&lut,&mut forward)}
        }
        line.clear()
    };
    for axis in 0..2{
        let mut bands=std::collections::BTreeMap::<u32,Vec<u32>>::new();
        for (k,_) in src.tex.iter(){bands.entry(k[1-axis]).or_default().push(k[axis])}
        for (band,mut pages) in bands{
            pages.sort_unstable();
            for off in band*EDGE..((band+1)*EDGE).min(src.size[1-axis]){
                if off&7==0{ctx.checkpoint()?}
                let mut next=0;
                for &page in &pages{
                    if page!=next{flush(&mut line)}
                    next=page+1;
                    let key=if axis==0{[page,band]}else{[band,page]};
                    let Some(tile)=src.tex.tile(key)else{continue};
                    let base=index.pos(key[0]*EDGE,key[1]*EDGE);
                    let k=(off%EDGE) as usize;
                    let n=(src.size[axis]-page*EDGE).min(EDGE) as usize;
                    for pos in 0..n{
                        let i=if axis==0{k*SIDE+pos}else{pos*SIDE+k};
                        let p=tile.pixel(i);
                        if p[3]==0{flush(&mut line)}
                        else{line.push((base+i,p))}
                    }
                }
                flush(&mut line)
            }
        }
    }
    src.map(Domain::Image,ctx,|x,y,p|if p[3]==0{p}else{rgb(plane[index.pos(x,y)],p[3])})
}
fn skin_color(src:Input<'_>,x:u32,y:u32)->bool{
    let mut weight=0f64;let mut sum=[0.;3];
    for j in [y,(y+1).min(src.size[1]-1)]{for i in [x,(x+1).min(src.size[0]-1)]{
        let p=src.at(i,j);
        weight+=p[3] as f64;
        for k in 0..3{sum[k]+=p[k] as f64*p[3] as f64}
    }}
    let unit=weight*257.;
    weight>0.&&sum[0]>=60.*unit&&sum[1]>=40.*unit&&sum[2]>=20.*unit&&sum[0]>=sum[2]&&sum[0]-sum[1]>=10.*unit
}
/// Compute local means and variances from a padded integral table, avoiding
/// a full-size image for each moment and colour channel.
pub(super) fn skin(src:Input<'_>,level:f64,restrict:bool,scale:f64,ctx:&Context)->Result<Tiles,String>{
    let mut selected=0u64;
    for (k,t) in src.tex.iter(){
        ctx.checkpoint()?;
        let [w,h]=valid(src.size,k);
        for y in 0..h{for x in 0..w{
            if t.pixel(y*SIDE+x)[3]!=0&&skin_color(src,k[0]*EDGE+x as u32,k[1]*EDGE+y as u32){selected+=1}
        }}
    }
    if restrict&&selected==0{return Ok(src.tex.clone())}
    let [w,h]=src.size.map(f64::from);
    let rate=(100.*selected as f64/(w*h)).max(1.);
    let radius=((32.*scale).max(1.)).min(w.min(h)/3.).min(w.min(h)/rate+1.) as usize;
    if radius==0{return Ok(src.tex.clone())}
    let stride=SIDE+2*radius+1;
    let mut prefix=vec![[0f64;7];stride*stride];
    let mut out=Tiles::default();
    for (key,t) in src.tex.iter(){
        ctx.checkpoint()?;
        let [x0,y0]=key.map(|v|v*EDGE);
        let [w,h]=valid(src.size,key);
        for j in 1..=h+2*radius{
            let mut line=[0.;7];
            for i in 1..=w+2*radius{
                let p=src.near((x0+i as u32) as i64-radius as i64-1,(y0+j as u32) as i64-radius as i64-1);
                let weight=p[3] as f64;
                line[0]+=weight;
                for k in 0..3{
                    let v=p[k] as f64/257.;
                    line[1+k]+=v*weight;line[4+k]+=v*v*weight
                }
                let n=j*stride+i;
                for k in 0..7{prefix[n][k]=prefix[n-stride][k]+line[k]}
            }
        }
        let mut pixels=t.read_pixels().into_owned();
        for y in 0..h{for x in 0..w{
            let p=&mut pixels[y*SIDE+x];
            if p[3]==0||restrict&&!skin_color(src,x0+x as u32,y0+y as u32){continue}
            let a=y*stride+x;let b=a+2*radius+1;
            let delta=(2*radius+1)*stride;
            let sum=|k:usize|prefix[b+delta][k]+prefix[a][k]-prefix[b][k]-prefix[a+delta][k];
            let weight=sum(0);
            for k in 0..3{
                let mean=sum(k+1)/weight;
                let variance=(sum(k+4)/weight-mean*mean).max(0.);
                let v=p[k] as f64/257.;
                let noise=0.5*((-v/(255.*level)).exp()+level*(v+1.)+1.);
                let gain=noise/(variance+noise)*(1.-(mean-v).abs()/256.);
                p[k]=word((v+gain*(mean-v))*257.)
            }
        }}
        put(&mut out,key,pixels)
    }
    Ok(out)
}
