use super::*;
use crate::spatial::{decode_srgb,encode_srgb};
use mousedraw_tone::{word,MAX};
type Rgb=[u16;3];
type Transform=Arc<Transform16BitExecutor>;
fn layout(p:&ColorProfile)->Layout{if p.color_space==DataColorSpace::Cmyk{Layout::Rgba}else{Layout::Rgb}}
fn transform(src:&ColorProfile,dst:&ColorProfile,intent:u8)->Result<Transform,String>{
    let intent=match intent{
        0=>RenderingIntent::Perceptual,1=>RenderingIntent::RelativeColorimetric,2=>RenderingIntent::Saturation,
        3=>RenderingIntent::AbsoluteColorimetric,_=>return Err(INVALID.into()),
    };
    let options=TransformOptions{rendering_intent:intent,prefer_fixed_point:false,allow_use_cicp_transfer:false,..Default::default()};
    src.create_transform_16bit(layout(src),dst,layout(dst),options).map_err(|e|format!("无法建立色彩转换（{e}）"))
}
#[inline]
fn run(t:&Transform,src:&[u16],dst:&mut[u16])->Result<(),String>{
    t.transform(src,dst).map_err(|e|format!("色彩转换失败（{e}）"))
}
fn black(p:&ColorProfile)->f64{
    p.black_point.as_ref().map_or(0.,|v|v.y.clamp(0.,0.25))
}
/// Map absolute darkness defined by the two profiles' black-point tags.
/// No numerical floor is invented for an RGB profile without this tag.
fn match_black(c:&mut [Rgb],src:f64,dst:f64){
    if (src-dst).abs()<1e-7{return}
    let table=decode_srgb();
    let k=(1.-dst)/(1.-src);
    for p in c{
        *p=p.map(|v|word(MAX*encode_srgb((dst+(table[v as usize] as f64-src)*k).clamp(0.,1.))))
    }
}
pub(super) struct Converter{pipeline:Option<Transform>,floors:[f64;2]}
impl Converter{
    pub(super) fn new(src:&Profile,dst:&Profile,intent:u8,bpc:bool)->Result<Self,String>{
        if src.kind.print()||dst.kind.print(){return Err(RGB_ONLY.into())}
        let same=src==dst||matches!(src.kind,Kind::None|Kind::Srgb)&&matches!(dst.kind,Kind::None|Kind::Srgb);
        if same{return Ok(Self{pipeline:None,floors:[0.;2]})}
        let a=src.decode()?;let b=dst.decode()?;
        let floors=if bpc&&intent!=3{[black(&a),black(&b)]}else{[0.;2]};
        Ok(Self{pipeline:Some(transform(&a,&b,intent)?),floors})
    }
    pub(super) fn apply(&self,src:&[Rgb],out:&mut [Rgb])->Result<(),String>{
        if src.len()!=out.len(){return Err(INVALID.into())}
        if let Some(op)=&self.pipeline{
            run(op,src.as_flattened(),out.as_flattened_mut())?;
            match_black(out,self.floors[0],self.floors[1])
        }else{out.copy_from_slice(src)}
        Ok(())
    }
}
pub struct Separation{pipeline:Transform,floors:[f64;2]}
impl Separation{
    pub fn new(s:&Settings)->Result<Self,String>{
        s.validate()?;
        if s.target.kind!=Kind::Print{return Err("请选择印刷设备的双向 CMYK ICC 配置文件".into())}
        let src=s.assigned.decode()?;let dst=s.target.decode()?;
        let floors=if s.compensate&&s.intent!=3{[black(&src),black(&dst)]}else{[0.;2]};
        Ok(Self{pipeline:transform(&src,&dst,s.intent)?,floors})
    }
    /// All channels follow normal ICC ink polarity. Alpha is supplied
    /// independently by the caller and never occupies the K channel.
    pub fn apply(&self,src:&[Rgb],out:&mut[[u16;4]])->Result<(),String>{
        if src.len()!=out.len(){return Err(INVALID.into())}
        if self.floors[0]==self.floors[1]{return run(&self.pipeline,src.as_flattened(),out.as_flattened_mut())}
        let mut temp=src.to_vec();
        match_black(&mut temp,self.floors[0],self.floors[1]);
        run(&self.pipeline,temp.as_flattened(),out.as_flattened_mut())
    }
}
pub(super) struct ResultColors{
    pub normal:Vec<Rgb>,
    pub proof:Vec<Rgb>,
    pub shown:Vec<Rgb>,
    pub ink:Option<Vec<[u16;4]>>,
    pub warning:Vec<bool>,
}
/// A deliberately approximate coated-paper simulator. It is not an ICC
/// device profile, and cannot be exported as a printer separation.
fn coated(c:Rgb,s:&Settings)->(Rgb,[u16;4]){
    let rgb=c.map(|q|q as f64/MAX);
    let peak=rgb.into_iter().fold(0f64,f64::max);
    let key=(1.-peak)*0.8;
    let inv=1./(1.-key);
    let base=rgb.map(|v|1.-v*inv);
    let limit=(2.85-key)/base.iter().sum::<f64>().max(1e-8);
    let ink=base.map(|v|v*limit.min(1.));
    let [cyan,magenta,yellow]=ink;
    // Different inks absorb some of their neighbours' bands. Negative
    // lobes and values beyond full solid density are not allowed.
    let channels=[0.90*cyan+0.06*magenta+0.04*yellow,
        0.10*cyan+0.84*magenta+0.06*yellow,0.08*cyan+0.10*magenta+0.82*yellow];
    let power=match s.intent{0=>1.08,2=>0.93,_=>1.};
    let floor=if s.ink||s.paper||s.intent==3{0.092}else{0.};
    let paper=if s.paper||s.intent==3{[0.975,0.959,0.915]}else{[1.;3]};
    let value=[0,1,2].map(|i|{
        let v=((1.-channels[i])*(1.-key)).clamp(0.,1.);
        let tone=if s.compensate&&s.intent!=3{v}else{(v-0.045).max(0.)/0.955};
        word(MAX*(floor+(paper[i]-floor)*tone.powf(power)))
    });
    (value,[cyan,magenta,yellow,key].map(|v|word(MAX*v)))
}
fn out_of_gamut(p:Rgb,q:Rgb)->bool{
    let [r,g,b]=[0,1,2].map(|k|p[k] as f64-q[k] as f64);
    let error=0.30*r*r+0.56*g*g+0.14*b*b;
    error>(MAX*0.034).powi(2)
}

pub(super) fn project(s:&Settings,view:View,input:&[Rgb],ctx:&Context)->Result<ResultColors,String>{
    s.validate()?;
    ctx.checkpoint()?;
    let display=Profile::builtin(Kind::Srgb);
    let mut normal=vec![[0;3];input.len()];
    Converter::new(&s.assigned,&display,1,true)?.apply(input,&mut normal)?;
    let mut proof=normal.clone();
    let mut warning=vec![false;input.len()];
    let mut ink=None;
    if view.proof||view.gamut{
        if s.target.kind==Kind::Coated{
            let mut estimated=Vec::with_capacity(input.len());
            let mut dry=s.clone();dry.paper=false;dry.ink=false;
            for (k,&v) in normal.iter().enumerate(){
                if k&4095==0{ctx.checkpoint()?}
                let (paper,inks)=coated(v,s);
                proof[k]=paper;estimated.push(inks);
                warning[k]=out_of_gamut(v,if !s.paper&&!s.ink{paper}else{coated(v,&dry).0});
            }
            ink=Some(estimated)
        }else{
            let src=s.assigned.decode()?;
            let target=s.target.decode()?;
            let device_ink=s.target.kind==Kind::Print;
            let screen=display.decode()?;
            let back=transform(&target,&screen,if s.paper{3}else{1})?;
            let check=transform(&target,&src,1)?;
            let mut returned=vec![[0;3];input.len()];
            if device_ink{
                let mut cmyk=vec![[0;4];input.len()];
                Separation::new(s)?.apply(input,&mut cmyk)?;
                run(&back,cmyk.as_flattened(),proof.as_flattened_mut())?;
                run(&check,cmyk.as_flattened(),returned.as_flattened_mut())?;
                ink=Some(cmyk)
            }else{
                let mut rgb=vec![[0;3];input.len()];
                Converter::new(&s.assigned,&s.target,s.intent,s.compensate)?.apply(input,&mut rgb)?;
                run(&back,rgb.as_flattened(),proof.as_flattened_mut())?;
                run(&check,rgb.as_flattened(),returned.as_flattened_mut())?;
            }
            if !s.paper&&!s.ink{
                let floor=black(&target);
                match_black(&mut proof,floor,0.);
            }
            for ((src,v),is_outside) in input.iter().zip(returned).zip(warning.iter_mut()){*is_outside=out_of_gamut(*src,v)}
        }
    }
    ctx.checkpoint()?;
    let mut shown=if view.proof{proof.clone()}else{normal.clone()};
    if view.gamut{
        let weight=s.strength as f64*0.01;
        for (v,&color) in shown.iter_mut().zip(&warning){
            if color{*v=[0,1,2].map(|k|word((1.-weight)*v[k] as f64+weight*257.*s.warning[k] as f64))}
        }
    }
    Ok(ResultColors{normal,proof,shown,warning,ink})
}

pub fn display_lut(s:&Settings,view:View,ctx:&Context)->Result<Option<Lut>,String>{
    s.validate()?;
    if !view.proof&&!view.gamut&&matches!(s.assigned.kind,Kind::None|Kind::Srgb){return Ok(None)}
    let grid:Vec<_>=(0..SIDE.pow(3)).map(|index|
        [index%SIDE,index/SIDE%SIDE,index/(SIDE*SIDE)].map(|n|((n*65535+16)/32) as u16)
    ).collect();
    let mapped=project(s,view,&grid,ctx)?;
    Ok(Some(mapped.shown.into_iter().map(|[r,g,b]|[r,g,b,65535]).collect::<Vec<_>>().into()))
}
#[inline]
pub fn lookup(map:Option<&Lut>,p:Color)->Color{
    let Some(lut)=map else{return p};
    if p[3]==0||lut.len()!=SIDE.pow(3){return p}
    let scaled=[p[0],p[1],p[2]].map(|x|x as f64*(32./MAX));
    let idx=scaled.map(|v|(v as usize).min(31));
    let delta=[0,1,2].map(|i|scaled[i]-idx[i] as f64);
    let mut rgb=[0f64;3];
    let offset=(idx[2]*SIDE+idx[1])*SIDE+idx[0];
    for v in 0..8{
        let [a,b,c]=[v&1,v>>1&1,v>>2];
        let q=lut[offset+a+b*SIDE+c*SIDE*SIDE];
        let w=if a==0{1.-delta[0]}else{delta[0]};
        let w=w*if b==0{1.-delta[1]}else{delta[1]};
        let w=w*if c==0{1.-delta[2]}else{delta[2]};
        for k in 0..3{rgb[k]+=w*q[k] as f64}
    }
    [word(rgb[0]),word(rgb[1]),word(rgb[2]),p[3]]
}
