//! Word-precision reference backend for the real-time catalog. The family
//! name identifies legacy recipes, not the hardware selected for this run.
use super::*;
fn rec709(p:Color)->f64{
    (0.2125*p[0] as f64+0.7154*p[1] as f64+0.0721*p[2] as f64)/MAX
}
fn normalize(p:Color)->[f64;3]{[p[0],p[1],p[2]].map(|n|n as f64/MAX)}
fn correction(src:Input<'_>,id:u16,v:[f64;3],ctx:&Context)->Result<Tiles,String>{
    let [a,b,_]=v;
    let exposure=a.exp2();
    let (s,c)=a.to_radians().sin_cos();
    src.map(Domain::Image,ctx,|_,_,p|{
        if p[3]==0{return p}
        let input=normalize(p);
        let [red,green,blue]=input;
        let y=rec709(p);
        let output=match id{
            69=>input.map(|n|n*exposure),
            70=>input.map(|n|n+a),
            71=>input.map(|n|0.5+(n-0.5)*a),
            72=>input.map(|n|y+(n-y)*a),
            73=>{
                let base=luma(p)/MAX;
                let i=0.595716*red-0.274453*green-0.321263*blue;
                let q=0.211456*red-0.522591*green+0.31135*blue;
                let u=c*i+s*q;let w=c*q-s*i;
                [base+0.9563*u+0.621*w,base-0.2721*u-0.6474*w,base-1.107*u+1.7046*w]
            }
            74=>{
                let balance=(a-5000.)*if a<5000.{0.0004}else{0.00006};
                let l=0.299*red+0.596*green+0.212*blue;
                let u=0.587*red-0.274*green-0.523*blue;
                let q=(0.114*red-0.322*green+0.311*blue+b*0.0005226).clamp(-0.5226,0.5226);
                let base=[l+u+q,0.956*l-0.272*u-1.105*q,0.621*l-0.647*u+1.702*q];
                std::array::from_fn(|k|{
                    let light=base[k];let tint=[0.93,0.54,0.][k];
                    let over=if light<0.5{light*tint*2.}else{1.-(1.-light)*(1.-tint)*2.};
                    light+(over-light)*balance
                })
            }
            75=>std::array::from_fn(|k|input[k]*v[k]),
            76=>input.map(|n|n+(0.5-y)*a),
            77=>[y;3],
            78=>input.map(|n|1.-n),
            79=>input.map(|n|(n*a).round()/a),
            _=>unreachable!()
        };
        rgb(output.map(|n|n*MAX),p[3])
    })
}
pub(super) fn convolution(src:Input<'_>,kernel:&[f64],ctx:&Context)->Result<Tiles,String>{
    if kernel.len()!=9{return Err("卷积核需要九个系数".into())}
    src.map(Domain::Image,ctx,|x,y,p|{
        if p[3]==0{return p}
        let mut channels=[0.;3];
        for (i,&weight) in kernel.iter().enumerate(){
            if weight==0.{continue}
            let q=src.near(x as i64+(i%3) as i64-1,y as i64+(i/3) as i64-1);
            for k in 0..3{channels[k]+=weight*q[k] as f64}
        }
        rgb(channels,p[3])
    })
}
fn contour(src:Input<'_>,id:u16,v:[f64;3],ctx:&Context)->Result<Tiles,String>{
    let [gain,levels,interval]=v;
    let step=if id==85{interval}else{levels};
    src.map(Domain::Image,ctx,|x,y,p|{
        if p[3]==0{return p}
        let intensity=|i:f64,j:f64|{
            let q=src.sample(x as f64+step*i,y as f64+step*j);
            if id==85{q[0] as f64/MAX}else{rec709(q)}
        };
        let diag=intensity(1.,1.)-intensity(-1.,-1.);
        let other=intensity(1.,-1.)-intensity(-1.,1.);
        let dx=diag+other+2.*(intensity(1.,0.)-intensity(-1.,0.));
        let dy=diag-other+2.*(intensity(0.,1.)-intensity(0.,-1.));
        let value=dx.hypot(dy);
        if id==85{
            let q=if value<gain{MAX/levels}else{0.};
            rgb(normalize(p).map(|v|(0.5+(v*levels).floor())*q),p[3])
        }else{
            gray(MAX*if id==86{1.-value*gain}else{value*gain},p[3])
        }
    })
}
fn soften(src:Input<'_>,distance:f64,detail:f64,vertical:bool,ctx:&Context)->Result<Tiles,String>{
    let weights=[0.18,0.15,0.12,0.09,0.05];
    src.map(Domain::Halo((distance*4.).ceil() as u32),ctx,|x,y,p|{
        let mut result=[0.;4];let mut sum=0.;
        for t in -4i32..=4{
            let offset=t as f64*distance;
            let q=if t==0{p}else if vertical{src.sample(x as f64,y as f64+offset)}
                else{src.sample(x as f64+offset,y as f64)};
            let squared=p.iter().zip(q).map(|(&a,b)|(a as f64-b as f64).powi(2)).sum::<f64>();
            let weight=weights[t.unsigned_abs() as usize]*(1.-squared.sqrt()/MAX*detail).max(0.);
            for k in 0..4{result[k]+=q[k] as f64*weight}
            sum+=weight;
        }
        result.map(|v|word(v/sum))
    })
}
pub(super) fn execute(src:Input<'_>,r:&Recipe,scale:f64,ctx:&Context)->Result<Tiles,String>{
    let id=r.code;
    let [a,b,c,d]=[0,1,2,3].map(|k|r.value(k));
    let sigma=(a*scale).max(0.3);
    match id{
        63=>return blur::smooth(src,[sigma;2],false,true,ctx),
        64=>return blur::smooth(src,[sigma.round().max(1.);2],true,true,ctx),
        65=>return convolution(src,&[-2.*a,-a,0.,-a,1.,a,0.,a,2.*a],ctx),
        66=>{
            let base=blur::smooth(src,[sigma;2],false,true,ctx)?;
            return contour(Input{tex:&base,size:src.size},85,[b,c,d],ctx)
        }
        67=>{
            let sat=correction(src,72,[b,0.,0.],ctx)?;
            let soft=blur::smooth(Input{tex:&sat,size:src.size},[sigma;2],false,true,ctx)?;
            return correction(Input{tex:&soft,size:src.size},76,[c,0.,0.],ctx)
        }
        68=>{
            let base=blur::smooth(src,[sigma.round().max(1.);2],true,true,ctx)?;
            return src.map(Domain::Image,ctx,|x,y,p|{
                let q=base.pixel(x,y);rgb(std::array::from_fn(|k|((p[k] as f64-q[k] as f64)*b).powi(2)/MAX),p[3])
            })
        }
        69..=79=>return correction(src,id,[a,b,c],ctx),
        85..=87=>return contour(src,id,[a,b,c],ctx),
        88=>{
            let t=soften(src,a,b,false,ctx)?;
            return soften(Input{tex:&t,size:src.size},a,b,true,ctx)
        }
        89=>return convolution(src,&r.values,ctx),
        _=>{}
    }
    let [w,h]=src.size.map(f64::from);
    let range=if id>=83{Domain::Full}else if id==82{Domain::Halo(sigma.ceil() as u32+1)}else{Domain::Image};
    src.map(range,ctx,|ix,iy,p|{
        let x=ix as f64;let y=iy as f64;
        match id{
            80=>{
                let step=sigma.max(2.);
                let line=(b*scale).max(0.75);
                let u=x+0.5;let v=(y+0.5)*w/h;
                let level=rec709(p);
                let drawn=[(u+v,1.),(u-v,0.75),(u+v-step/2.,0.5),(u-v-step/2.,0.3)]
                    .into_iter().any(|(s,k)|level<k&&(s+1e-7).rem_euclid(step)<=line+1e-6);
                gray(if drawn{0.}else{MAX},p[3])
            }
            81|82=>{
                let step=sigma.max(1.);
                let center=|z:f64|((z+0.5)/step).floor()*step+0.5*step-0.5;
                let (u,v)=(center(x),center(y));let q=src.sample(u,v);
                if id==82{return q}
                gray(if (u-x).hypot(v-y)<=0.5*step*(1.-rec709(q)){0.}else{MAX},p[3])
            }
            83|84=>{
                let (nx,ny)=((x+0.5-c*w)/(a*w),(y+0.5-d*h)/(a*w));
                let rr=nx*nx+ny*ny;if rr>1.{return CLEAR}
                let z=(1.-rr).sqrt();let bend=b*z-(1.-b*b*rr).max(0.).sqrt();
                let glass=id==83;
                let k=if glass{-bend}else{0.5*bend};
                let ox=if glass{c}else{0.5};let oy=if glass{0.5+(d-0.5)*h/w}else{0.5};
                let sample=src.sample((ox+k*nx)*w-0.5,(oy+k*ny)*h-0.5);
                if !glass{return sample}
                let shine=2.5*(1.-z.sqrt().sqrt());
                rgb(normalize(sample).map(|n|(n+shine)*MAX),65535)
            }
            _=>unreachable!()
        }
    })
}
