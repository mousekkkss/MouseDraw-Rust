//! Colour corrections in straight 16-bit space. Except for the explicit
//! quantization filter, a channel is rounded only on writeback.
use super::*;
type Triple=[f64;3];
pub(super) fn light([r,g,b]:Triple)->f64{0.2125*r+0.7154*g+0.0721*b}
fn mono([r,g,b]:Triple)->f64{0.299*r+0.587*g+0.114*b}
fn unit(v:f64)->f64{v.clamp(0.,1.)}
pub(super) fn normalize(p:Color)->Triple{[p[0],p[1],p[2]].map(|v|v as f64/MAX)}
fn scale(y:f64,to:f64)->f64{if y.abs()<1e-12{1.}else{to/y}}
fn interpolate(a:f64,b:f64,t:f64)->f64{a+(b-a)*t}
fn overlay(v:f64,t:f64)->f64{
    if v<0.5{2.*t*v}else{1.-2.*(1.-v)*(1.-t)}
}
pub(super) fn to_hsl([r,g,b]:Triple)->Triple{
    let hi=r.max(g).max(b);let lo=r.min(g).min(b);
    let spread=hi-lo;let mid=(hi+lo)*0.5;
    if spread<1e-12{return [0.,0.,mid]}
    let angle=if hi==r{(g-b)/spread}else if hi==g{2.+(b-r)/spread}else{4.+(r-g)/spread};
    [(angle/6.).rem_euclid(1.),spread/(2.*mid.min(1.-mid)),mid]
}
pub(super) fn from_hsl([h,s,l]:Triple)->Triple{
    let chroma=s*l.min(1.-l);
    [0.,8.,4.].map(|offset|{
        let t=(h*12.+offset).rem_euclid(12.);
        l-chroma*(t-3.).min(9.-t).clamp(-1.,1.)
    })
}
fn temperature(k:f64)->Triple{
    let t=k*0.01;
    let r=if t<=66.{1.}else{1.2929361861*(t-60.).powf(-0.1332047592)};
    let g=if t<=66.{0.3900815788*t.ln()-0.6318414438}else{1.1298908609*(t-60.).powf(-0.0755148492)};
    let b=if t>=66.{1.}else if t<=19.{0.}else{0.5432067891*(t-10.).ln()-1.1962540891};
    [r,g,b].map(unit)
}
fn wb([r,g,b]:Triple,kelvin:f64,tint:f64)->Triple{
    let y=mono([r,g,b]);
    let i=0.595716*r-0.274453*g-0.321263*b;
    let q=(0.211456*r-0.522591*g+0.311135*b+tint*0.0005226).clamp(-0.5,0.5);
    let shift=(kelvin.min(8000.)-5000.)*if kelvin<5000.{0.0004}else{0.00006};
    let base=[y+0.9563*i+0.621*q,y-0.2721*i-0.6474*q,y-1.107*i+1.7046*q].map(unit);
    let warm=[0.93,0.54,0.];
    std::array::from_fn(|k|interpolate(base[k],overlay(base[k],warm[k]),shift))
}
fn tones(l:f64,shadow:f64,mid:f64,high:f64)->f64{
    let dark=l.powf(1./(1.+shadow.abs()));
    let bright=(1.-l).powf(1./(2.-high.abs()));
    let mut result=l+4.*l*(1.-l)*(l-0.5)*mid;
    if shadow!=0.{result+=shadow.signum()*(dark-0.76*dark*dark-l).max(0.)}
    if high!=0.{result+=high.signum()*(1.-bright+0.8*bright*bright-l).min(0.)}
    unit(result)
}
fn average(src:Input<'_>,ctx:&Context)->Result<Triple,String>{
    let mut total=0u64;let mut sum=[0u64;3];
    for (_,t) in src.tex.iter(){
        ctx.checkpoint()?;
        for p in t.rows().flatten(){
            if p[3]==0{continue}
            total+=1;
            for i in 0..3{sum[i]+=u64::from(p[i])}
        }
    }
    Ok(sum.map(|v|v as f64/(total.max(1) as f64*MAX)))
}
fn histogram(src:Input<'_>,channel:Option<usize>,ctx:&Context)->Result<Vec<u64>,String>{
    let mut hist=vec![0u64;65536];
    for (_,t) in src.tex.iter(){
        ctx.checkpoint()?;
        for p in t.rows().flatten(){
            if p[3]==0{continue}
            if let Some(c)=channel{hist[p[c] as usize]+=1}
            else{for &v in &p[..3]{hist[v as usize]+=1}}
        }
    }
    Ok(hist)
}
pub(super) fn quantile(hist:&[u64],q:f64,reverse:bool)->f64{
    let target=hist.iter().sum::<u64>() as f64*q;
    let mut count=0;
    for n in 0..hist.len(){
        let i=if reverse{hist.len()-n-1}else{n};
        count+=hist[i];
        if hist[i]!=0&&count as f64>=target{return i as f64}
    }
    if reverse{MAX}else{0.}
}
fn reduce(hist:&[u64],levels:usize,ctx:&Context)->Result<Vec<u16>,String>{
    let mut means:Vec<_>=(0..levels).map(|i|MAX*i as f64/(levels-1) as f64).collect();
    let mut map=vec![0;65536];
    let mut clusters=vec![[0.;2];levels];
    // A monotonic cursor classifies every occupied word in linear time.
    for _ in 0..=10{
        ctx.checkpoint()?;
        let mut k=0;
        clusters.fill([0.;2]);
        for (i,&weight) in hist.iter().enumerate(){
            while k+1<levels&&2.*i as f64>means[k]+means[k+1]{k+=1}
            map[i]=word(means[k]);
            clusters[k][0]+=weight as f64;clusters[k][1]+=weight as f64*i as f64;
        }
        let mut movement=0f64;
        for (center,[w,s]) in means.iter_mut().zip(clusters.iter().copied()){
            if w>0.{movement=movement.max((*center-s/w).abs());*center=s/w}
        }
        if movement<=0.01{break}
    }
    Ok(map)
}
fn ranges(src:Input<'_>,r:&Recipe,ctx:&Context)->Result<Tiles,String>{
    if matches!(r.code,181|188){
        let hist=histogram(src,None,ctx)?;
        let lut=if r.code==188{reduce(&hist,r.value(0).round() as usize,ctx)?}else{
            let count=hist.iter().sum::<u64>().max(1) as f64;
            let mut sum=0;
            hist.into_iter().map(|n|{sum+=n;word(sum as f64*MAX/count)}).collect()
        };
        return src.map(Domain::Image,ctx,|_,_,mut p|{
            if p[3]!=0{for v in &mut p[..3]{*v=lut[*v as usize]}}
            p
        })
    }
    if r.code==176{
        let rgb=average(src,ctx)?;let y=mono(rgb);
        let bias=(rgb[2]-y).abs()*0.564+(rgb[0]-y).abs()*0.713;
        if bias*255.<r.value(0){return Ok(src.tex.clone())}
    }
    let tail=match r.code{176=>r.value(1),180=>r.value(0),_=>0.};
    let mut mapping=[[0.,1.];3];
    for (i,target) in mapping.iter_mut().enumerate(){
        let hist=histogram(src,Some(i),ctx)?;
        let min=quantile(&hist,tail,false);let max=quantile(&hist,tail,true);
        if max>min{
            let pad=(max-min)*r.value(2)*0.5;
            let low=(min-pad).max(0.);let high=(max+pad).min(MAX);
            *target=[low,MAX/(high-low)]
        }
    }
    src.map(Domain::Image,ctx,|_,_,p|{
        if p[3]==0{return p}
        rgb(std::array::from_fn(|i|(f64::from(p[i])-mapping[i][0])*mapping[i][1]),p[3])
    })
}
pub(super) fn execute(src:Input<'_>,r:&Recipe,scale_factor:f64,ctx:&Context)->Result<Tiles,String>{
    match r.code{
        174|183|186|187=>return atmosphere::execute(src,r,scale_factor,ctx),
        176|180..=182|188=>return ranges(src,r,ctx),
        _=>()
    }
    let [a,b,c,d,e,f]=[0,1,2,3,4,5].map(|i|r.value(i));
    let fg=r.fg.map(|v|v as f64/255.);let bg=r.bg.map(|v|v as f64/255.);
    let palette=[to_hsl(fg),to_hsl(bg)];
    let mean=if matches!(r.code,164|175){average(src,ctx)?}else{[0.;3]};
    let threshold=light(mean)*a;
    let exponent=mean.map(|v|if v>1./MAX&&v<1.-1./MAX{-0.3/v.log10()}else{1.});
    let kelvin=temperature(a.max(1000.));let white=temperature(6500.);
    let gains=[0,1,2].map(|i|interpolate(1.,kelvin[i]/white[i],b*0.01));
    src.map(Domain::Image,ctx,|_,row,p|{
        if p[3]==0{return p}
        let v=normalize(p);let lum=light(v);let y=mono(v);
        let output:Triple=match r.code{
            162=>[v[0]*a,v[1]*b,v[2]*c],
            163=>{let [h,s,l]=to_hsl(v);from_hsl([h+a-0.5,unit(s*b),unit(2.*l*c)])}
            164=>[if lum>=threshold{1.}else{0.};3],
            165=>std::array::from_fn(|i|interpolate(v[i],[1.2*y,y,0.8*y][i],a*0.01)),
            166=>v.map(|x|interpolate(lum,x,0.5+0.5*a)),
            167=>std::array::from_fn(|i|v[i].powf([a,b,c][i])),
            168=>{
                let m=1.+if b<0.{0.8*b}else{b};
                v.map(|x|x*m+(127.*(1.-m)+128.*a)/255.)
            }
            169=>std::array::from_fn(|i|interpolate(v[i],interpolate(fg[i],bg[i],lum),a*0.01)),
            170=>{
                let dist=a+b*row as f64/src.size[1] as f64;
                let inv=unit(1./(1.-dist));
                v.map(|x|interpolate(x,unit(x-dist.max(0.))*inv,c*0.01))
            }
            171=>std::array::from_fn(|i|{
                let x=v[i];
                let low=interpolate(x,x.max(interpolate(fg[i],x,lum)),a);
                let high=interpolate(x,low.min(interpolate(low,bg[i],lum)),b);
                interpolate(low,high,lum)
            }),
            172=>{let k=scale(y,tones(y,a,b,c));v.map(|v|v*k)}
            173=>std::array::from_fn(|i|interpolate(v[i],overlay(lum,fg[i]),a*0.01)),
            175=>std::array::from_fn(|i|v[i].powf(exponent[i])),
            177=>wb(v,a,b),
            178=>{
                let peak=v[0].max(v[1]).max(v[2]);
                let intensity=a*(v[0]+v[1]+v[2]-3.*peak);
                v.map(|x|interpolate(x,peak,intensity))
            }
            179=>{
                let pivot=(100.-a)*0.005;
                let bright=y>pivot;
                let [h,s,_]=palette[usize::from(bright)];
                let tone=from_hsl([h,s,y]);
                let strength=(y-pivot).abs()/(if bright{1.-pivot}else{pivot}).max(1e-7);
                std::array::from_fn(|i|interpolate(v[i],interpolate(y,tone[i],strength),b*0.01))
            }
            184=>{
                let target=std::array::from_fn(|i|{
                    let x=v[i];
                    let mask=match d.round() as u8{0=>(1.-x)*0.5,1=>0.5-(x-0.5).abs(),_=>x*0.5};
                    unit(x+mask*r.value(i)*0.01)
                });
                let ratio=if e>0.{scale(mono(target),y)}else{1.};
                target.map(|x|x*ratio)
            }
            185=>std::array::from_fn(|i|v[i]*gains[i]),
            189=>{
                let [h,s,l]=to_hsl(v);let peak=l+s*l.min(1.-l);
                let dist=(h-b).abs();let correction=a*(-c*dist.min(1.-dist).powi(2)).exp();
                let warm=f>0.&&correction>0.;
                let sat=if peak<=0.{0.}else{unit(2.*(1.-l/peak)+if warm{correction*e}else{0.})};
                let level=peak*(1.-sat*0.5);
                let saturation=if level<=0.||level>=1.{0.}else{(peak-level)/level.min(1.-level)};
                from_hsl([if warm{h}else{h+correction*d},saturation,level])
            }
            190=>std::array::from_fn(|i|(0..3).map(|k|v[k]*r.value(i*3+k)).sum()),
            _=>unreachable!()
        };
        rgb(output.map(|x|x*MAX),p[3])
    })
}
