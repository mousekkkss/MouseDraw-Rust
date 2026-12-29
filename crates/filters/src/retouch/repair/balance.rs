use super::*;

fn luminance(p:Color)->f64{0.2126*p[0]as f64+0.7152*p[1]as f64+0.0722*p[2]as f64}

/// A pair of separable rolling sums isolates texture from the source tone.
/// Source transparency is a weight, so a clear border introduces no dark halo.
pub(super) fn transfer(w:&Window,o:Repair,values:&mut[Color],ctx:&Context)->Result<(),String>{
    let r=2+(o.diffusion.min(7)as usize*17+5)/10;
    let mut horiz=vec![[0f64;2];values.len()];
    for y in 0..w.h{
        ctx.checkpoint()?;
        let mut sum=[0.;2];
        let row=&values[y*w.w..(y+1)*w.w];
        for k in 0..w.w+r{
            if k<w.w{
                let p=row[k];let a=p[3]as f64;
                sum[0]+=a*luminance(p);sum[1]+=a;
            }
            if k>r*2{
                let p=row[k-2*r-1];let a=p[3]as f64;
                sum[0]-=a*luminance(p);sum[1]-=a;
            }
            if k>=r{horiz[y*w.w+k-r]=sum;}
        }
    }
    let mut cols=vec![[0f64;2];w.w];
    for k in 0..w.h+r{
        ctx.checkpoint()?;
        for (x,sum) in cols.iter_mut().enumerate(){
            if k<w.h{
                let q=horiz[k*w.w+x];
                sum[0]+=q[0];sum[1]+=q[1];
            }
            if k>r*2{
                let q=horiz[(k-2*r-1)*w.w+x];
                sum[0]-=q[0];sum[1]-=q[1];
            }
            if k<r{continue}
            let i=(k-r)*w.w+x;
            if w.coverage[i]==0||sum[1]<=0.{continue}
            let detail=luminance(values[i])-sum[0]/sum[1];
            for c in 0..3{values[i][c]=word(w.image[i][c]as f64+detail);}
            values[i][3]=word(values[i][3]as f64*(detail.abs()/771.).min(1.));
        }
    }
    Ok(())
}

/// Estimate boundary residuals separately from high-frequency donor detail.
/// The initialization interpolates both ends of each connected scanline;
/// alternating Gauss-Seidel passes then diffuse corrections around corners.
pub(super) fn adapt(w:&Window,o:Repair,values:&mut[Color],field:Option<&[u32]>,ctx:&Context)->Result<(),String>{
    let mut residual=vec![[0f32;4];values.len()];
    let mut total=[0f64;4];
    let mut edge=Vec::<(u32,[f32;3])>::new();
    for i in 0..values.len(){
        if i&8191==0{ctx.checkpoint()?}
        if w.coverage[i]==0||values[i][3]==0{continue}
        let [x,y]=w.xy(i);
        let mut sum=[0f32;4];
        for n in w.neighbors(i){
            if w.coverage[n]>0||w.image[n][3]<2048{continue}
            let q=match field{
                None=>values[n],
                Some(f)=>{
                    let [u,v]=w.xy(f[i]as usize);let [a,b]=w.xy(n);
                    w.index(u+a-x,v+b-y).filter(|&k|w.valid[k]>0).map_or(values[i],|k|w.image[k])
                }
            };
            if q[3]<2048{continue}
            let rgb=[0,1,2].map(|c|w.image[n][c]as f32-q[c]as f32);
            let contrast=rgb.iter().fold(0f32,|n,v|n.max(v.abs()));
            let a=1./(1.+(contrast/30840.).powi(2));
            for c in 0..3{sum[c]+=a*rgb[c];}sum[3]+=a;
        }
        if sum[3]>0.{
            for c in 0..4{total[c]+=sum[c]as f64;}
            let color=[0,1,2].map(|c|sum[c]/sum[3]);
            residual[i]=[color[0],color[1],color[2],1.];
            edge.push((i as u32,color));
        }
    }
    if total[3]==0.{return Ok(())}
    let fallback=[0,1,2].map(|k|(total[k]/total[3])as f32);
    for (axis,count,span,stride) in [(0,w.h,w.w,1),(1,w.w,w.h,w.w)]{
        for k in 0..count{
            if k&63==0{ctx.checkpoint()?}
            let start=if axis==0{k*w.w}else{k};
            let mut j=0;
            while j<span{
                let mut i=start+j*stride;
                if w.coverage[i]==0||residual[i][3]>0.{j+=1;continue}
                let a=j;
                while j<span&&w.coverage[start+j*stride]>0&&residual[start+j*stride][3]==0.{j+=1;}
                let left=if a>0&&residual[i-stride][3]>0.{Some(residual[i-stride])}else{None};
                let right=if j<span&&residual[start+j*stride][3]>0.{Some(residual[start+j*stride])}else{None};
                for at in a..j{
                    let f=(at-a+1)as f32/(j-a+1)as f32;
                    for c in 0..3{
                        let v=match (left,right){
                            (Some(l),Some(r))=>l[c]+(r[c]-l[c])*f,
                            (Some(v),_)|(_,Some(v))=>v[c],
                            _=>fallback[c],
                        };
                        residual[i][c]=if axis==0{v}else{0.5*(v+residual[i][c])};
                    }
                    i+=stride;
                }
            }
        }
    }
    let pin=4./(1.+o.diffusion.min(7)as f32*0.2);
    for pass in 0..2+o.diffusion.min(7)as usize{
        for n in 0..values.len(){
            if n&8191==0{ctx.checkpoint()?}
            let i=if pass%2==0{n}else{values.len()-1-n};
            if w.coverage[i]==0{continue}
            let mut sum=[0f32;3];let mut count=0.;
            for j in w.neighbors(i){
                if w.coverage[j]==0{continue}
                for c in 0..3{sum[c]+=residual[j][c];}
                count+=1.;
            }
            if count>0.{for c in 0..3{residual[i][c]=sum[c]/count;}}
        }
        for &(i,anchor) in &edge{
            let r=&mut residual[i as usize];
            for c in 0..3{r[c]=(r[c]+anchor[c]*pin)/(1.+pin);}
        }
    }
    let weight=(o.color.min(10)as f64*0.1).sqrt();
    for (i,p) in values.iter_mut().enumerate(){
        if w.coverage[i]==0{continue}
        for c in 0..3{p[c]=word(p[c]as f64+weight*residual[i][c]as f64);}
    }
    Ok(())
}
