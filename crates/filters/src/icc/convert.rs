use super::*;
use super::engine::Converter;
use mousedraw_canvas::tiles::BYTES;
fn visible(d:&Document)->Job{
    Job{layer:d.active,target_mask:false,visible:true,steps:vec![],source:Tiles::default(),output:Output::New}
}
pub fn issue(d:&Document)->Option<&'static str>{
    if d.layers.iter().any(|l|{
        effect::protected(l)||effect::has_stack(l)||l.metadata.keys().any(|k|k.starts_with("mousedraw.crop.pixels")||k.contains("style")||k.contains("gradient"))
        ||l.metadata.get(effect::OLD_ROW).is_some_and(|v|["\"gradient\":{","\"comic\":{","\"style\":{"].iter().any(|k|v.contains(k)))
    }){Some("含可编辑对象、效果或保留的裁剪原稿，请创建合成副本。")}
    else{None}
}
pub fn working_bytes(d:&Document,copy:bool)->usize{
    let pages=d.layers.iter().fold(0usize,|n,l|n.saturating_add(l.pixels.len()));
    let limit=(d.width.div_ceil(128) as usize)*(d.height.div_ceil(128) as usize);
    let count=if copy{pages.min(limit).saturating_mul(2)}else{pages};
    count.saturating_mul(BYTES).saturating_add(56<<20)
}
fn raster(t:&Tiles,op:&Converter,depth:Depth,ctx:&Context)->Result<Tiles,String>{
    let mut result=t.clone();
    let mut work=vec![[0;3];mousedraw_canvas::PIXELS];
    let mut mapped=work.clone();
    for (key,tile) in t.iter(){
        ctx.checkpoint()?;
        let mut rgba=tile.read_pixels().into_owned();
        for (dst,p) in work.iter_mut().zip(&rgba){*dst=[p[0],p[1],p[2]]}
        op.apply(&work,&mut mapped)?;
        for (p,&[r,g,b]) in rgba.iter_mut().zip(&mapped){
            if p[3]==0{continue}
            let color=[r,g,b,p[3]];
            if depth==Depth::Eight{
                let [r,g,b,_]=rgba16(rgba8(color));*p=[r,g,b,p[3]]
            }else{*p=color}
        }
        if !tile.matches_pixels(&rgba){crate::render::put(&mut result,key,rgba)}
    }
    Ok(result)
}
pub fn convert(d:&Document,s:&Settings,to:Profile,intent:u8,compensate:bool,copy:bool,budget:usize,ctx:&Context)->Result<Document,String>{
    s.validate()?;
    if to.kind.print()||to.kind==Kind::None{return Err(RGB_ONLY.into())}
    if !copy&&let Some(e)=issue(d){return Err(e.into())}
    if working_bytes(d,copy)>budget{return Err(crate::MEMORY.into())}
    ctx.checkpoint()?;
    let op=Converter::new(&s.assigned,&to,intent,compensate)?;
    let mut next=if copy{
        let pixels=crate::render::source(d,&visible(d),ctx)?;
        let mut doc=Document::new(d.width,d.height,d.depth)?;
        doc.active_mut().pixels=raster(&pixels,&op,d.depth,ctx)?;
        doc.active_mut().name="转换副本".into();doc.dpi=d.dpi;doc.paper=d.paper;
        doc
    }else{
        let mut doc=d.clone();
        for l in &mut doc.layers{if !l.group{l.pixels=raster(&l.pixels,&op,d.depth,ctx)?}}
        doc
    };
    let mut assigned=s.clone();assigned.assigned=to;
    assigned.apply(&mut next)?;
    next.validate()?;ctx.checkpoint()?;
    Ok(next)
}

#[derive(Clone)]
pub struct Image{
    size:Coord,
    values:Arc<[[u16;3]]>,
    alpha:Arc<[u16]>,
}
#[derive(Clone,Debug)]
pub struct Sample{
    pub color:Color,pub normal:[u16;3],pub proof:[u16;3],pub ink:Option<[u16;4]>,pub warning:bool,
}
impl Image{
    pub fn new(d:&Document,limit:u32,ctx:&Context)->Result<Self,String>{
        let size=crate::proof::size(d.dimensions(),limit.clamp(1,760));
        let reduced=crate::proof::shrink(d,&visible(d),size,ctx)?;
        let mut values=Vec::with_capacity((size[0]*size[1]) as usize);
        let mut alpha=Vec::with_capacity(values.capacity());
        for y in 0..size[1]{
            if y&15==0{ctx.checkpoint()?}
            let mut x=0;
            while x<size[0]{
                let row=reduced.row(x,y,size[0]);
                for &[r,g,b,a] in row{values.push([r,g,b]);alpha.push(a)}
                x+=row.len() as u32;
            }
        }
        Ok(Self{size,values:values.into(),alpha:alpha.into()})
    }
    fn display(&self,rgb:&[[u16;3]])->Vec<[u8;4]>{
        self.alpha.iter().zip(rgb).map(|(&a,&[r,g,b])|rgba8([r,g,b,a])).collect()
    }
}
fn measure(doc:&Document,p:Spot,ctx:&Context)->Result<Color,String>{
    if p.x>=doc.width||p.y>=doc.height||!SIZES.contains(&p.size){return Err("取样点超出画布".into())}
    let r=p.size/2;let x=p.x.saturating_sub(r);
    let mut row=vec![[0;4];((p.x+r+1).min(doc.width)-x) as usize];
    let mut total=[0u64;4];let mut n=0;
    for y in p.y.saturating_sub(r)..=(p.y+r).min(doc.height-1){
        ctx.checkpoint()?;
        sample_span(doc,x,y,false,&mut row);
        for c in &row{
            let a=c[3] as u64;
            for k in 0..3{total[k]+=c[k] as u64*a}
            total[3]+=a;n+=1;
        }
    }
    let mass=total[3];
    Ok(if mass==0{[0;4]}else{
        let [r,g,b]=[0,1,2].map(|k|((total[k]+mass/2)/mass) as u16);
        [r,g,b,((mass+n/2)/n) as u16]
    })
}

pub struct PreviewColors{
    pub picture:Proof,pub samples:Vec<Sample>,pub outside:f64,
}
/// Build a reduced before/after image and independently sample the full
/// resolution composite. A conversion preview converts to the destination
/// and back to the display. Assignment only changes interpretation.
pub fn preview(d:&Document,image:&Image,source:&Settings,s:&Settings,view:View,destination:Option<(&Profile,u8,bool)>,ctx:&Context)->Result<PreviewColors,String>{
    let mut before=vec![[0;3];image.alpha.len()];
    Converter::new(&source.assigned,&Profile::builtin(Kind::Srgb),1,true)?.apply(&image.values,&mut before)?;
    ctx.checkpoint()?;
    let value=if let Some((target,intent,compensate))=destination{
        let mut projected=vec![[0;3];image.alpha.len()];
        Converter::new(&source.assigned,target,intent,compensate)?.apply(&image.values,&mut projected)?;
        let mut opts=s.clone();opts.assigned=target.clone();
        engine::project(&opts,View::default(),&projected,ctx)?
    }else{engine::project(s,view,&image.values,ctx)?};
    let picture=Proof{before:image.display(&before),after:image.display(&value.shown),size:image.size};
    let (mut count,mut affected)=(0u32,0u32);
    for (&a,&outside) in image.alpha.iter().zip(&value.warning){if a!=0{count+=1;affected+=u32::from(outside)}}
    drop(value);
    let outside=100.*affected as f64/count.max(1) as f64;
    let mut samples=Vec::with_capacity(s.samples.len());
    if !s.samples.is_empty(){
        let data=s.samples.iter().map(|&p|measure(d,p,ctx)).collect::<Result<Vec<_>,_>>()?;
        let colors=data.iter().map(|p|[p[0],p[1],p[2]]).collect::<Vec<_>>();
        let mapped=engine::project(s,View{proof:true,gamut:false},&colors,ctx)?;
        for (k,color) in data.into_iter().enumerate(){
            samples.push(Sample{color,normal:mapped.normal[k],proof:mapped.proof[k],ink:mapped.ink.as_ref().map(|v|v[k]),warning:mapped.warning[k]})
        }
    }
    Ok(PreviewColors{picture,samples,outside})
}
