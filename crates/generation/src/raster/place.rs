use super::*;
use mousedraw_refine::Project;

fn placement(plan:&Plan,src:[u32;2])->Result<([u32;2],[i64;2])>{
    let [w,h]=area_size(plan.target());
    let [a,b]=src;
    let mode=if plan.area.is_some(){Placement::Stretch}else{plan.params.placement};
    let sx=f64::from(w)/f64::from(a);let sy=f64::from(h)/f64::from(b);
    let scale=match mode{Placement::Cover=>sx.max(sy),Placement::Fit=>sx.min(sy),_=>1.};
    let scaled=if mode==Placement::Stretch{[w,h]}else{src.map(|v|(f64::from(v)*scale).round().max(1.)as u32)};
    if scaled.contains(&0){return Err(SIZE_ERROR.into());}
    // Browser Canvas used floor here, especially important for a negative
    // half-pixel offset when the excess source size is odd.
    let offset=[0,1].map(|k|(i64::from([w,h][k])-i64::from(scaled[k])).div_euclid(2));
    Ok((scaled,offset))
}
fn edge(plan:&Plan,x:u32,y:u32)->u16{
    let [l,t,w,h]=plan.target().map(|v|v as u32);
    let feather=if plan.region.is_some(){plan.frame_fade}else{plan.params.edge_fade};
    if feather==0{return 65535;}
    let width=(feather as f64).min(w.min(h)as f64*0.5).max(1.);
    let mut distance=width;
    if l>0{distance=distance.min(x as f64);}
    if t>0{distance=distance.min(y as f64);}
    if l+w<plan.canvas[0]{distance=distance.min((w-x-1)as f64);}
    if t+h<plan.canvas[1]{distance=distance.min((h-y-1)as f64);}
    let f=distance/width;
    (65535.*f*f*(3.-2.*f)).round()as u16
}
/// Source pixel centres and normalized area weights. Cover may have a
/// virtual scaled image many times larger than the target; never allocate it.
#[derive(Clone,Copy)]
struct Span{start:f64,end:f64,first:u32,last:u32}
impl Span{
    fn sample(at:i64,n:u32,m:u32)->Option<Self>{
        if at<0||at>=i64::from(m){return None;}
        let ratio=f64::from(n)/f64::from(m);
        let (a,b)=if ratio>=1.{(at as f64*ratio,(at+1)as f64*ratio)}else{
            let a=((at as f64+0.5)*ratio-0.5).clamp(0.,(n-1)as f64);(a,a+1.)
        };
        Some(Self{start:a,end:b,first:a.floor()as u32,last:(b.ceil()as u32).min(n)})
    }
    fn weight(self,i:u32)->f64{
        (self.end.min(f64::from(i+1))-self.start.max(f64::from(i))).max(0.)/(self.end-self.start)
    }
}
fn sample(plane:&Plane,x:Span,y:Span)->Color{
    if x.last==x.first+1&&y.last==y.first+1{return plane.pixels.pixel(x.first,y.first);}
    let mut sum=[0.;4];
    for j in y.first..y.last{
        let wy=y.weight(j);
        for i in x.first..x.last{
            let c=plane.pixels.pixel(i,j);
            let wa=x.weight(i)*wy*f64::from(c[3]);
            sum[3]+=wa;
            for k in 0..3{sum[k]+=wa*f64::from(c[k]);}
        }
    }
    if sum[3]<0.5{return CLEAR;}
    [(sum[0]/sum[3]).round()as u16,(sum[1]/sum[3]).round()as u16,
        (sum[2]/sum[3]).round()as u16,sum[3].round()as u16]
}
/// Produce a standalone sparse page set. Selection and source coverage refer
/// to the confirmed source, even if the live selection has since changed.
pub fn layer_pixels(plan:&Plan,data:&[u8],coverage:Option<&Selection>,depth:Depth,budget:usize,ctx:&Context)->Result<Tiles>{
    if !inside(plan.target(),plan.canvas)||coverage.is_some_and(|s|s.size()!=plan.canvas){return Err(SIZE_ERROR.into());}
    let [x,y,w,h]=plan.target().map(|i|i as u32);
    let target_pages=[(x%EDGE)+w,(y%EDGE)+h];
    let room=reserve(budget,storage(target_pages).saturating_add(w as usize*64))?;
    let info=mousedraw_refine::image_info_with_context(data,ctx)?;
    let plane=Plane::decode(data,whole(info.size),room,ctx)?;
    let ([sw,sh],[dx,dy])=placement(plan,plane.size())?;
    let cols:Vec<_>=(0..w).map(|i|Span::sample(i64::from(i)-dx,plane.size()[0],sw)).collect();
    let mut row=buf(w as usize,CLEAR)?;
    let mut result=Tiles::default();
    for j in 0..h{
        step(ctx,j)?;
        let Some(v)=Span::sample(i64::from(j)-dy,plane.size()[1],sh)else{continue;};
        for (i,pixel)in row.iter_mut().enumerate(){
            let Some(u)=cols[i]else{*pixel=CLEAR;continue;};
            let mut p=sample(&plane,u,v);
            let k=i as u32;
            if let Some(s)=coverage{p[3]=mul(p[3],s.value(x+k,y+j));}
            p[3]=mul(p[3],edge(plan,k,j));
            if depth==Depth::Eight{p=canvas::rgba16(rgba8(p));}
            *pixel=if p[3]==0{CLEAR}else{p};
        }
        result.blit([x,y+j],[w,1],&row,plan.canvas[0]);
    }
    Ok(result)
}
/// Convert one already-composited image into a normal layer at its own
/// document coordinates. The base and all input layers remain independent.
pub fn flatten(plane:&Plane,size:[u32;2],depth:Depth,budget:usize,ctx:&Context)->Result<Tiles>{
    if !inside(plane.area,size){return Err(SIZE_ERROR.into());}
    if plane.area==whole(size)&&depth==Depth::Sixteen{return Ok(plane.pixels.clone());}
    let [l,t,w,h]=plane.area.map(|i|i as u32);
    reserve(budget,storage([l%EDGE+w,t%EDGE+h])+w as usize*8)?;
    let mut out=Tiles::default();
    let mut row=buf(w as usize,CLEAR)?;
    for j in 0..h{
        step(ctx,j)?;
        for(i,v)in row.iter_mut().enumerate(){
            let p=plane.pixels.pixel(i as u32,j);
            *v=if depth==Depth::Eight{canvas::rgba16(rgba8(p))}else{p};
        }
        out.blit([l,t+j],[w,1],&row,size[0]);
    }
    Ok(out)
}
/// One atomic edit. A late result is initially hidden, preserving everything
/// the artist has added, the active layer, and any currently visible variant.
pub fn insert(doc:&mut Document,plan:&Plan,pixels:Tiles,late:bool,budget:usize,ctx:&Context)->Result<u64>{
    ctx.checkpoint()?;
    if doc.dimensions()!=plan.canvas||doc.layers.len()>=canvas::MAX_LAYERS{return Err("画布尺寸或图层容量已变化，候选保留在历史中".into());}
    let blend=Blend::from_code(&plan.params.result_blend).filter(|b|BLENDS.contains(b)).ok_or("结果混合模式不可用")?;
    let mut next=doc.clone();
    let id=next.next_id();
    let service=if plan.params.rat.is_some(){"Rat"}else{"NAI"};
    let mut label=plan.params.mode.name().to_string();
    if let Some(key)=&plan.region{
        let mut project=Project::read_with_limit(&next,budget,ctx)?;
        let frame=project.boxes.iter_mut().find(|f|f.id==*key).ok_or("目标精修框已移除，候选保留在历史中")?;
        let expect=padded(frame.area,plan.canvas,if plan.params.mode==Mode::Text{0}else{frame.overlap})?;
        if expect!=plan.target(){return Err("精修框范围已变化，请先核对历史记录".into());}
        label=frame.name.clone();
        if !late{
            frame.locked=true;
            project.write_with_limit(&mut next,budget,ctx)?;
            for old in mousedraw_refine::candidates(&next,key){
                if let Some(l)=next.layer_mut(old){l.visible=false;}
            }
        }
    }
    let mut layer=Layer::empty(id,format!("{service} · {label} · {}",plan.seed));
    layer.pixels=pixels;
    layer.visible=!late;
    layer.opacity=(plan.params.result_opacity*65535.).round()as u16;
    layer.blend=blend;
    mousedraw_refine::note(&mut layer,plan.region.as_deref())?;
    next.layers.push(layer);
    if !late{next.active=id;next.edit_mask=false;}
    next.validate()?;
    ctx.checkpoint()?;
    *doc=next;
    Ok(id)
}
