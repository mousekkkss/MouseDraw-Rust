//! Native-word thresholding with coverage weights. Histogram positions use
//! exact sample values. Normalizing a moment does not reduce the sample grid.
use super::Context;
type Bin=(f64,f64);
fn quantile(bins:&[Bin],p:f64)->f64{
    let mut total=0.;
    let mut best=(f64::INFINITY,bins[0].0);
    for &(x,w) in &bins[..bins.len()-1]{
        total+=w;
        let distance=(total-p).abs();
        if distance<best.0{best=(distance,x)}
        if total>=p{break}
    }
    best.1
}
fn modes(bins:&[Bin],minimum:bool,ctx:&Context)->Result<Option<f64>,String>{
    let start=bins[0].0;let span=bins.last().unwrap().0-start;
    let n=1+(span as usize).min(1023);
    let dx=span/(n-1) as f64;
    let mut a=vec![0.;n];let mut b=a.clone();
    for &(x,w) in bins{a[(((x-start)/dx).round() as usize).min(n-1)]+=w}
    for iteration in 0..=4096{
        if iteration&63==0{ctx.checkpoint()?}
        let mut peaks=[0usize;3];let mut count=0;
        let mut pos=0;
        while pos<n&&count<3{
            let mut last=pos;
            while last+1<n&&a[last+1]==a[pos]{last+=1}
            if a[pos]>0.&&(pos==0||a[pos]>a[pos-1])&&(last+1==n||a[pos]>a[last+1]){
                peaks[count]=(pos+last)/2;count+=1
            }
            pos=last+1
        }
        if count<2{return Ok(None)}
        if count==2{
            let [i,j,_]=peaks;let mid=(i+j) as f64*0.5;
            let t=if minimum{
                (i+1..j).min_by(|&a0,&a1|a[a0].total_cmp(&a[a1])
                    .then_with(||(mid-a0 as f64).abs().total_cmp(&(mid-a1 as f64).abs()))).map_or(mid,|v|v as f64)
            }else{mid};
            return Ok(Some(start+(t*dx).floor()))
        }
        for i in 0..n{b[i]=(a[i.saturating_sub(1)]+a[i]+a[(i+1).min(n-1)])/3.}
        std::mem::swap(&mut a,&mut b)
    }
    Ok(None)
}
/// Compare every split on small histograms. For very dense distributions,
/// bracket the candidate on weighted groups and re-evaluate the neighbourhood
/// using all original sample values.
fn fuzzy(bins:&[Bin],shanbhag:bool,ctx:&Context)->Result<usize,String>{
    let n=bins.len();
    let jump=if n<=1536{1}else{n.div_ceil(768)};
    let range=if jump==1{0..n-1}else{
        let coarse:Vec<_>=bins.chunks(jump).map(|part|{
            let (mean,mass)=part.iter().fold((0.,0.),|(sum,w),&(x,v)|(sum+x*v,w+v));(mean/mass,mass)
        }).collect();
        let k=fuzzy(&coarse,shanbhag,ctx)?*jump;
        k.saturating_sub(jump)..(k+2*jump).min(n-1)
    };
    let span=bins[n-1].0-bins[0].0;
    let mut prefix=Vec::with_capacity(n+1);
    prefix.push((0.,0.));
    for &(x,w) in bins{
        let &(p,s)=prefix.last().unwrap();
        prefix.push((p+w,s+w*(x-bins[0].0)/span))
    }
    let (total,moment)=prefix[n];
    let mut best=(f64::INFINITY,0);
    for i in range{
        if i&7==0{ctx.checkpoint()?}
        let (left,sum)=prefix[i+1];
        let right=total-left;
        let cost=if shanbhag{
            let mut balance=0.;
            for (j,&(_,w)) in bins.iter().enumerate(){
                if j<=i{balance-=w/left*(-0.5*prefix[j].0/left).ln_1p()}
                else{balance+=w/right*(-0.5*(total-prefix[j+1].0)/right).ln_1p()}
            }
            balance.abs()
        }else{
            let centroids=[sum/left,(moment-sum)/right];
            let mut entropy=0.;
            for (j,&(x,w)) in bins.iter().enumerate(){
                let delta=((x-bins[0].0)/span-centroids[usize::from(j>i)]).abs();
                if delta>1e-14{entropy+=w*(delta.ln_1p()-delta*delta.ln()/(1.+delta))}
            }
            entropy
        };
        if cost<best.0{best=(cost,i)}
    }
    Ok(best.1)
}
pub(super) fn choose(hist:&[u64],method:u8,ctx:&Context)->Result<u16,String>{
    let total=hist.iter().sum::<u64>() as f64;
    let bins:Vec<Bin>=hist.iter().enumerate().filter_map(|(i,&v)|
        (v>0).then(||(i as f64,v as f64/total))).collect();
    if bins.len()<2{return Ok((bins.first().map_or(0.,|q|q.0) as u16).min(65534))}
    let a=bins[0].0;let b=bins.last().unwrap().0;
    if bins.len()==2{return Ok(a as u16)}
    let bound=|q:f64|q.clamp(a,b-1.) as u16;
    if method==4{return Ok(bound(quantile(&bins,0.5)))}
    if matches!(method,1|11){return Ok(bound(bins[fuzzy(&bins,method==11,ctx)?].0))}
    let mut moments=[0.;5];
    for &(x,p) in &bins{
        let v=(x-a)/(b-a);
        for (slot,z) in moments.iter_mut().zip([v,v*v,v*v*v,p.ln(),p]){*slot+=p*z}
    }
    let [m1,m2,m3,entropy,energy]=moments;
    let avg=bound(a+(b-a)*m1+1e-9);
    match method{
        0=>return Ok(avg),
        2|3=>return Ok(modes(&bins,method==2,ctx)?.map_or(avg,bound)),
        5|10=>{
            let mut t=if method==5{bound(0.5*(a+b))}else{a as u16};
            for _ in 0..256{
                ctx.checkpoint()?;
                let mut weight=0.;let mut part=0.;
                for &(x,p) in bins.iter().take_while(|q|q.0<=t as f64){part+=(x-a)*p;weight+=p}
                if !(0.0..1.0).contains(&weight)||weight==0.{break}
                let next=bound(a+0.5*(part/weight+((b-a)*m1-part)/(1.-weight))+1e-9);
                if next==t{break}
                t=next
            }
            return Ok(t)
        }
        8=>{
            let variance=m2-m1*m1;
            if variance<=1e-14{return Ok(avg)}
            let c=(m1*m3-m2*m2)/variance;let s=(m3-m1*m2)/variance;
            let width=(s*s-4.*c).max(0.).sqrt();
            if width<=1e-14{return Ok(avg)}
            return Ok(bound(quantile(&bins,((width+s)*0.5-m1)/width)))
        }
        _=>()
    }
    let mut best=(f64::NEG_INFINITY,avg);
    let (mut left,mut mean,mut square,mut log,mut sum_sq)=(0.,0.,0.,0.,0.);
    for &(x,w) in &bins[..bins.len()-1]{
        let z=(x-a)/(b-a);
        left+=w;mean+=w*z;square+=w*z*z;log+=w*w.ln();sum_sq+=w*w;
        let right=1.-left;
        if right<=1e-14{break}
        let u=mean/left;let v=(m1-mean)/right;
        let score=match method{
            7=>(left*right).ln()-log/left-(entropy-log)/right,
            9=>{
                let l=square/left-u*u;let r=(m2-square)/right-v*v;
                if l<=1e-14||r<=1e-14{continue}
                -left*(l/(left*left)).ln()-right*(r/(right*right)).ln()
            }
            12=>{
                if energy<=sum_sq{continue}
                2.*(left*right).ln()-(sum_sq*(energy-sum_sq)).ln()
            }
            _=>left*right*(v-u).powi(2)
        };
        if score>best.0{best=(score,x as u16)}
    }
    Ok(best.1)
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn labels_separated_only_in_the_low_byte(){
        let ctx=Context::standalone();
        let mut hist=vec![0;65536];
        hist[1000]=65534;hist[1001]=65534;
        for mode in 0..=12{assert_eq!(choose(&hist,mode,&ctx).unwrap(),1000)}
        hist[1005]=65534;hist[1006]=65534;
        for mode in 0..=12{
            let t=choose(&hist,mode,&ctx).unwrap();assert!((1000..1006).contains(&t))
        }
        assert_eq!(choose(&hist,6,&ctx).unwrap(),1001)
    }
}
