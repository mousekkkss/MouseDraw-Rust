use super::*;
use std::sync::{Arc,OnceLock};
type Triple=[f64;3];
type Table=Vec<OnceLock<Box<[Rgb]>>>;
pub struct Program{
    pub settings:Arc<Adjustment>,
    channels:Option<Table>,
    band_table:Option<Vec<Triple>>,
    match_coefficients:(Triple,Triple),
}
impl Program{
    pub fn compile(a:Arc<Adjustment>)->Result<Self,String>{
        a.validate()?;
        // Build a 256-code page on first access. A flat brush stroke touching
        // a few channels need not populate a dense 3 x 65536 curve table.
        let channels=matches!(a.command,78|79|83..=85|90).then(||
            (0..256).map(|_|OnceLock::new()).collect()
        );
        let band_table=(a.command==80&&!a.colorize&&a.bands.iter().any(|b|b.shift!=[0.;3])).then(||
            (0..=360).map(|angle|{
                let mut entry=[0.;3];
                for b in &a.bands{
                    let t=b.weight(angle as f64);
                    for i in 0..3{entry[i]+=t*b.shift[i]}
                }
                entry
            }).collect()
        );
        let mut scale=[1.;3];let mut offset=[0.;3];
        if a.command==94{
            for k in 0..3{
                let factor=a.values[usize::from(k>0)]*0.01;
                let weight=1.-a.values[2]*0.01;
                if let (Some(src),Some(target))=(a.source,a.target){
                    if src.spread[k]>1.&&target.spread[k]>1.{
                        scale[k]=(src.spread[k]/target.spread[k]).clamp(0.15,5.);
                    }
                    let desired=if k>0&&a.neutralize{0.}else{src.mean[k]};
                    offset[k]=(desired-target.mean[k]*scale[k])*factor*weight*257.;
                }
                scale[k]=1.+weight*(factor*scale[k]-1.);
            }
        }
        Ok(Self{settings:a,channels,band_table,match_coefficients:(scale,offset)})
    }
    fn evaluate_curve(&self,input:u16)->Rgb{
        let a=&self.settings;let v=&a.values;let x=input as f64;
        let apply=|i:usize,n:f64|{
            if a.command==79{return curve(&a.curves[i],n)}
            let j=i*5;
            let t=(n/257.-v[j])/(v[j+2]-v[j]);
            (v[j+3]+(v[j+4]-v[j+3])*t.clamp(0.,1.).powf(1./v[j+1]))*257.
        };
        match a.command{
            78|79=>{
                let rgb=apply(0,x);
                std::array::from_fn(|i|word(apply(i+1,rgb)))
            }
            83=>[!input;3],
            84=>[word((x-32896.)*1.01*(100.+v[1])/(101.-v[1])+v[0]*655.35+32896.);3],
            85=>[word(MAX*(x/MAX*v[0].exp2()+v[1]).clamp(0.,1.).powf(1./v[2]));3],
            90=>[word((x/MAX*(v[0]-1.)).round()*MAX/(v[0]-1.));3],
            _=>[input;3],
        }
    }
    pub fn apply(&self,p:Pixel,x:u32,y:u32)->Pixel{
        if p[3]==0{return p}
        if let Some(table)=&self.channels{
            let mut out=p;
            for (k,n) in out[..3].iter_mut().enumerate(){
                let start=*n&0xff00;
                let page=table[(start>>8) as usize].get_or_init(||
                    (0..=255).map(|i|self.evaluate_curve(start+i)).collect::<Vec<_>>().into_boxed_slice());
                *n=page[(*n&255) as usize][k];
            }
            if !self.settings.alpha_curve.is_empty(){
                out[3]=word(curve(&self.settings.alpha_curve,p[3]as f64));
            }
            return out
        }
        let a=&self.settings;let v=&a.values;
        let [red,green,blue,alpha]=p.map(f64::from);
        let rgb=[red,green,blue];let fg=a.fg.map(f64::from);
        let high=red.max(green).max(blue);let low=red.min(green).min(blue);
        let delta=high-low;
        let light=luma(p);let lum=light/MAX;
        let mut result:Triple=match a.command{
            81=>{
                let dark=(1.-2.*lum).max(0.);let bright=(2.*lum-1.).max(0.);
                std::array::from_fn(|i|rgb[i]+257.*(v[i]*dark+v[3+i]*(1.-dark-bright)+v[6+i]*bright))
            }
            86=>{
                let scale=1.+0.01*(v[0]*(1.-delta/MAX)+v[1]);
                rgb.map(|n|light+(n-light)*scale)
            }
            87=>std::array::from_fn(|i|rgb[i]+0.01*v[0]*(fg[i]-rgb[i])),
            88=>{
                let mix=|c:&[f64]|(c[0]*red+c[1]*green+c[2]*blue+c[3]*MAX)*0.01;
                if a.monochrome{[mix(&a.gray);3]}else{std::array::from_fn(|i|mix(&v[4*i..4*i+4]))}
            }
            89=>if let Some(c)=&a.cube{c.sample(rgb.map(|n|n/MAX)).map(f64::from)}
                else{[(red/MAX).powf(0.94)*MAX+(12.*lum-6.)*257.,green*0.99+514.,blue*0.9+5140.*(1.-lum)]},
            91=>[if light>=word(v[0]*257.) as f64{MAX}else{0.};3],
            92=>{
                let position=if a.reverse{1.-lum}else{lum};
                let (value,t)=ramp(&a.stops,position*MAX);
                let d=if a.dither{noise(x,y)*257.}else{0.};
                std::array::from_fn(|k|rgb[k]+t*(value[k]+d-rgb[k]))
            }
            94=>{
                let (scale,offset)=self.match_coefficients;
                let target_l=light*scale[0]+offset[0];
                let r=target_l+(red-light)*scale[1]+offset[1];
                let b=target_l+(blue-light)*scale[2]+offset[2];
                [r,(target_l-0.299*r-0.114*b)/0.587,b]
            }
            80|82|93|95=>{
                let h=if delta==0.{0.}else if high==red{(green-blue)/delta}
                    else if high==green{2.+(blue-red)/delta}else{4.+(red-green)/delta};
                let h=h.rem_euclid(6.);let sector=h.floor() as usize;let f=h.fract();
                let next=(sector+1)%6;
                match a.command{
                    82=>{
                        let z=low+delta*(v[sector]*(1.-f)+v[next]*f)*0.01;
                        let mid=0.5*(fg[0].max(fg[1]).max(fg[2])+fg[0].min(fg[1]).min(fg[2]));
                        let k=if a.tint{(1.-(2.*z/MAX-1.).abs()).max(0.)}else{0.};
                        fg.map(|n|z+(n-mid)*k)
                    }
                    93=>{
                        let tint=delta/MAX;
                        let white=(1.-tint)*(2.*lum-1.).max(0.);
                        let black=(1.-tint)*(1.-2.*lum).max(0.);
                        let neutral=1.-white-black-tint;
                        let component=|i:usize|tint*((1.-f)*v[4*sector+i]+f*v[4*next+i])
                            +white*v[24+i]+neutral*v[28+i]+black*v[32+i];
                        let density=component(3);
                        std::array::from_fn(|i|rgb[i]-655.35*(density+component(i))*if a.relative{1.-rgb[i]/MAX}else{1.})
                    }
                    _=>{
                        let weight=if a.command==95{coverage(rgb,&a.samples,v[3])}else{1.};
                        if weight<=0.{return p}
                        let adjusted=if a.command==95&&a.replace{
                            let sample=a.samples.iter().find(|p|!p.exclude).map_or([0;3],|p|p.color);
                            std::array::from_fn(|i|transfer(rgb[i],sample[i] as f64,fg[i]))
                        }else{
                            let mut shift=[v[0],v[1],v[2]];
                            if let Some(table)=&self.band_table&&delta>0.{
                                let degree=h*60.;let index=(degree.floor() as usize).min(359);
                                for i in 0..3{
                                    let start=table[index][i];
                                    shift[i]+=start+degree.fract()*(table[index+1][i]-start)
                                }
                            }
                            let mid=(high+low)/(2.*MAX);
                            let sat=if delta>0.{delta/MAX/(1.-(2.*mid-1.).abs())}else{0.};
                            let [hue,saturation,offset]=if a.colorize{
                                [a.toning[0]/60.,a.toning[1]*0.01,a.toning[2]]
                            }else{
                                [h+shift[0]/60.,sat*(1.+0.01*shift[1]),shift[2].clamp(-100.,100.)]
                            };
                            let l=mid+offset*0.01*if offset<0.{mid}else{1.-mid};
                            hsl(hue,saturation.clamp(0.,1.),l)
                        };
                        std::array::from_fn(|i|rgb[i]+weight*(adjusted[i]-rgb[i]))
                    }
                }
            }
            _=>rgb
        };
        if a.command==81&&a.preserve||a.command==87&&v[1]>0.{
            let y=result[0]*0.299+result[1]*0.587+result[2]*0.114;
            let mut gain=1f64;
            for n in result{
                if n>y{gain=gain.min((MAX-light)/(n-y))}
                else if n<y{gain=gain.min(light/(y-n))}
            }
            result=result.map(|n|light+(n-y)*gain)
        }
        [word(result[0]),word(result[1]),word(result[2]),alpha as u16]
    }
}
fn hsl(hue:f64,sat:f64,light:f64)->Triple{
    let amplitude=sat*light.min(1.-light);
    [0.,8.,4.].map(|k|{
        let p=(2.*hue+k).rem_euclid(12.);
        MAX*(light-amplitude*(p-3.).min(9.-p).clamp(-1.,1.))
    })
}
fn transfer(v:f64,src:f64,dst:f64)->f64{
    if v==src{dst}else if v<src{dst*v/src}else{dst+(v-src)*(MAX-dst)/(MAX-src)}
}
fn noise(x:u32,y:u32)->f64{(52.9829189*(0.06711056*x as f64+0.00583715*y as f64).fract()).fract()-0.5}
fn ramp(stops:&[Stop],position:f64)->(Triple,f64){
    let index=stops.partition_point(|s|s.at as f64<=position);
    let i=index.saturating_sub(1);let j=index.min(stops.len()-1);
    let a=stops[i];let b=stops[j];
    if i==j||a.at==b.at{return (a.color.map(f64::from),a.opacity as f64/MAX)}
    let x=((position-a.at as f64)/(b.at-a.at) as f64).clamp(0.,1.);
    let mid=(a.mid as f64/65536.).clamp(1./65536.,65535./65536.);
    let f=if x<mid{0.5*x/mid}else{0.5+0.5*(x-mid)/(1.-mid)};
    let values=std::array::from_fn(|k|a.color[k] as f64*(1.-f)+b.color[k] as f64*f);
    (values,(a.opacity as f64*(1.-f)+b.opacity as f64*f)/MAX)
}
fn coverage(rgb:Triple,samples:&[Sample],tolerance:f64)->f64{
    let limit=(tolerance*1.5).max(0.0001)*257.;
    let mut nearest=[f64::INFINITY;2];
    for s in samples{
        let [dr,dg,db]=std::array::from_fn(|i|rgb[i]-s.color[i] as f64);
        let gain=0.5*(rgb[0]+s.color[0] as f64)/MAX;
        let distance=(2.+gain)*dr*dr+4.*dg*dg+(3.-gain)*db*db;
        let n=usize::from(s.exclude);
        nearest[n]=nearest[n].min(distance)
    }
    let [yes,no]=nearest.map(|v|{
        let t=(1.5-v.sqrt()/(2.*limit)).clamp(0.,1.);
        t*t*(3.-2.*t)
    });
    yes*(1.-no)
}
