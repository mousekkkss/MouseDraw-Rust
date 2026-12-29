//! Native solid, gradient and pattern fill layers. A private record carries
//! only the validated recipe. It cannot select a local path or an attachment.
use super::*;
use fill::{Kind as Shape,Material,Point,Spec,Work};
use tileset::{Pool,Tile};
use sha2::{Digest,Sha256};

const INVALID:&str="填充层的参数、图案或参考尺寸无效";
const PREVIEW:&str="倾斜、透视、特殊平铺等填充方式在 Photoshop 中按现有图层像素显示";
const STALE:&str="填充层的扩展设置已变化或损坏，将使用 Photoshop 参数与原有像素";
const PARTIAL:&str="部分填充的高精度扩展未能写入，已保留 Photoshop 原生填充，请保存 MDS 正本";
const MAX:usize=2<<20;
pub(super) fn key(k:&[u8;4])->bool{matches!(k,b"PtFl"|b"GdFl"|b"SoCo"|b"mDfi")}

fn span(shape:Shape,angle:f64,size:[u32;2])->f64{
    let [w,h]=size.map(f64::from);
    let (s,c)=angle.to_radians().sin_cos();
    let span=(w/c.abs().max(1e-12)).min(h/s.abs().max(1e-12));
    if shape==Shape::Linear{span}else{span/2.}
}
fn ramp_fields(spec:&Spec,size:[u32;2],b:&mut Budget<'_>)->Res<Option<Fields>>{
    let (aspect,shear)=spec.aspect();
    let linear=spec.kind==Shape::Linear;
    let angle=spec.angle();
    let scale=spec.start.distance(spec.end)/span(spec.kind,angle,size);
    if spec.spread!=fill::Spread::Clamp||spec.perspective.is_some()||shear.abs()>1e-6||
        (aspect<0.&&spec.kind==Shape::Angle)||!(0.00001..=100.).contains(&scale)||aspect.abs()>20.{
        return Ok(None);
    }
    let center=if linear{Point{x:(spec.start.x+spec.end.x)*0.5,y:(spec.start.y+spec.end.y)*0.5}}else{spec.start};
    let [w,h]=size.map(f64::from);
    let name=match spec.kind{
        Shape::Linear=>"Lnr ",Shape::Radial=>"Rdl ",Shape::Reflected=>"Rflc",
        Shape::Diamond=>"Dmnd",Shape::Angle=>"Angl",
    };
    if !gradient::representable(&spec.ramp){b.warn("特殊渐变曲线已写成 256 个可编辑色标，原始曲线保留在扩展参数中");}
    let ramp=gradient::projection(&spec.ramp,false)?;
    let mut fields=Fields::from([
        ("Grad".into(),gradient::native(&ramp)),
        ("gradientsInterpolationMethod".into(),gradient::interpolation(ramp.method)),
        ("Type".into(),Field::choice("GrdT",name)),("Angl".into(),degrees(angle)),
        ("Rvrs".into(),Field::Bool(spec.reverse)),("Dthr".into(),Field::Bool(spec.dither)),
        ("Scl ".into(),percent(scale)),("Algn".into(),Field::Bool(false)),
        ("Ofst".into(),point(percent(center.x/w-0.5),percent(center.y/h-0.5))),
    ]);
    if (aspect.abs()-1.).abs()>1e-7{fields.insert("gradientAspectRatio".into(),Field::Real(aspect.abs()));}
    Ok(Some(fields))
}
fn pattern_fields(spec:&Spec,material:&fill::Pattern,ptrn:Field)->Option<Fields>{
    let [width,height]=material.tile.size().map(f64::from);
    let (aspect,shear)=spec.aspect();
    let scale=spec.start.distance(spec.end)/width;
    if spec.perspective.is_some()||shear.abs()>1e-6||(aspect-height/width).abs()>1e-6||
        material.mode==fill::Repeat::Single||material.direction!=fill::Direction::Both||
        !(0.0001..=100.).contains(&scale){return None;}
    Some(Fields::from([
        ("Ptrn".into(),ptrn),("Lnkd".into(),Field::Bool(material.linked)),
        ("Algn".into(),Field::Bool(false)),("Scl ".into(),percent(scale)),
        ("Angl".into(),degrees(spec.angle())),
        ("phase".into(),point(Field::Real(spec.start.x),Field::Real(spec.start.y))),
    ]))
}
fn pattern_record(spec:&Spec,p:&fill::Pattern,tile:&Tiles,pool:&mut Pool,b:&mut Budget<'_>)->Res<(String,Option<Fields>)>{
    let field=pool.add(p.tile.size(),tile,None,b)?;
    let id=get(record(&field).ok_or(INVALID)?,"Idnt").ok_or(INVALID)?.to_owned();
    let Some(mut controls)=pattern_fields(spec,p,field)else{return Ok((id,None))};
    if p.mode!=fill::Repeat::Repeat||p.colors!=fill::Tint::Original{
        // Reverse and flip have a period of two cells on each axis. Build
        // the repeating unit without the user's translation or rotation.
        let repeat=if p.mode==fill::Repeat::Repeat{1}else{2};
        let size=p.tile.size().map(|x|x*repeat);
        if size[0].max(size[1])>16384||u64::from(size[0])*u64::from(size[1])>16*1024*1024{
            return Ok((id,None));
        }
        let mut unit=Spec::swatch(p.tile.clone());
        unit.fill=spec.fill.clone();
        let mut work=Work::new(b.ctx,b.free);
        let Ok(source)=fill::Source::new(&unit,Some(tile),Depth::Sixteen,1.,&mut work)else{
            b.ctx.checkpoint()?;return Ok((id,None));
        };
        let scratch=b.free-work.remaining();b.free=work.remaining();
        let native=pool.insert(size,|y,row|{
            for (x,pixel) in row.iter_mut().enumerate(){*pixel=source.pixel(x as u32,y);}
        },None,b);
        b.free+=scratch;
        let Ok(native)=native else{b.ctx.checkpoint()?;return Ok((id,None));};
        controls.insert("Ptrn".into(),native);
    }
    Ok((id,Some(controls)))
}
fn render_tag(key:[u8;4],fields:&Fields)->extra::Block{
    let mut data=Vec::new();
    descriptor::write(&mut data,"null",fields);
    data.resize(data.len().next_multiple_of(4),0);
    (key,data)
}
fn signature(native:Option<([u8;4],&[u8])>,id:&str,pool:&Pool)->Res<[u8;32]>{
    let mut hash=Sha256::new();hash.update(b"FILL");
    if let Some((tag,bytes))=native{
        hash.update(tag);hash.update(bytes);
        if tag==*b"PtFl"{
            let (_,d)=descriptor::Reader::new(bytes).descriptor().ok_or(INVALID)?;
            let mapped=get(object(&d,"Ptrn").ok_or(INVALID)?,"Idnt").ok_or(INVALID)?;
            if mapped!=id{hash.update(pool.signature(mapped).ok_or(INVALID)?);}
        }
    }
    if !id.is_empty(){hash.update(pool.signature(id).ok_or(INVALID)?);}
    Ok(hash.finalize().into())
}
pub(super) fn encode(doc:&Document,layer:&Layer,pool:&mut Pool,b:&mut Budget<'_>)->Res<Vec<extra::Block>>{
    let mut spec=fill::open(layer)?;
    let mut id=String::new();
    let mut rows=Vec::new();
    match &spec.fill{
        Some(Material::Solid{color,rgb16})=>{
            let fields=Fields::from([("Clr ".into(),rgb(fill::words(color,*rgb16)?))]);
            rows.push(render_tag(*b"SoCo",&fields));
        }
        Some(Material::Pattern(p))=>{
            let mut work=Work::new(b.ctx,b.free);
            let tile=fill::pattern_tile(doc,&spec,&mut work)?.ok_or(INVALID)?;
            let before=b.free;b.free=work.remaining();
            let generated=pattern_record(&spec,p,&tile,pool,b);
            b.free+=before-work.remaining();
            let (original,projected)=generated?;
            id=original;
            if let Some(f)=projected{rows.push(render_tag(*b"PtFl",&f));}
        }
        None=>{
            if let Some(f)=ramp_fields(&spec,doc.dimensions(),b)?{rows.push(render_tag(*b"GdFl",&f));}
        }
    }
    if rows.is_empty(){b.warn(PREVIEW);}
    if let Some(Material::Pattern(p))=&mut spec.fill{
        p.tile.attachment=None;p.tile.data=None;p.tile.id=id.clone();
    }
    match extension(doc,layer,&spec,&id,rows.first(),pool,b){
        Ok(content)=>rows.push((*b"mDfi",content)),
        Err(e)if rows.is_empty()=>return Err(e),
        Err(_)=>{b.ctx.checkpoint()?;b.warn(PARTIAL);}
    }
    Ok(rows)
}
fn extension(doc:&Document,layer:&Layer,spec:&Spec,id:&str,native:Option<&extra::Block>,pool:&Pool,b:&Budget<'_>)->Res<Vec<u8>>{
    let signed=signature(native.map(|(k,d)|(*k,d.as_slice())),id,pool)?;
    let mut data=Vec::from(signed);
    serde_json::to_writer(&mut data,spec).map_err(|_|INVALID)?;
    if data.len()>MAX||data.len()>b.free/4{return Err(LIMIT.into());}
    let mut content=b"MFI1".to_vec();
    content.extend_from_slice(&(data.len()as u32).to_be_bytes());
    content.extend_from_slice(&crate::object::seal(layer,doc.dimensions(),doc.depth,&data,b.ctx)?);
    content.extend(data);
    Ok(content)
}
fn gradient_spec(f:&Fields,size:[u32;2])->Res<Spec>{
    let mut ramp=gradient::parse(object(f,"Grad").ok_or(INVALID)?)?;
    ramp.method=gradient::method(f);
    let mut spec=Spec::new(size,ramp);
    spec.kind=match get(f,"Type"){
        Some("Angl")=>Shape::Angle,Some("Rflc")=>Shape::Reflected,Some("Rdl ")=>Shape::Radial,
        Some("Dmnd")=>Shape::Diamond,Some("Lnr ")|None=>Shape::Linear,_=>return Err(INVALID.into()),
    };
    let [w,h]=size.map(f64::from);
    let [ox,oy]=coords(f,"Ofst");
    let angle=number(f,"Angl",0.);
    let extent=span(spec.kind,angle,size)*amount(f,"Scl ",1.);
    let (s,c)=angle.to_radians().sin_cos();
    let (dx,dy)=(extent*c,-extent*s);
    let bias=if spec.kind==Shape::Linear{0.5}else{0.};
    let start=Point{x:w*(0.5+ox/100.)-dx*bias,y:h*(0.5+oy/100.)-dy*bias};
    let ratio=number(f,"gradientAspectRatio",1.);
    spec.set_line(start,start.translated(dx,dy),Some(if ratio>20.{ratio/100.}else{ratio}));
    spec.reverse=flag(f,"Rvrs",false);
    spec.dither=flag(f,"Dthr",false);
    spec.validate()?;
    Ok(spec)
}
fn from_native<'a>(key:[u8;4],raw:&[u8],pool:&'a Pool,size:[u32;2],b:&Budget<'_>)->Res<(Spec,Option<&'a Tile>)>{
    if raw.len()>MAX||raw.len()>b.free/16{return Err(LIMIT.into());}
    let (_,f)=descriptor::Reader::new(raw).descriptor().ok_or(INVALID)?;
    Ok(match &key{
        b"SoCo"=>(Spec::solid(color(&f,"Clr ").ok_or(INVALID)?),None),
        b"GdFl"=>(gradient_spec(&f,size)?,None),
        b"PtFl"=>{
            let field=f.get("Ptrn").ok_or(INVALID)?;
            let tile=pool.find(field).ok_or(INVALID)?;
            let label=record(field).and_then(|m|get(m,"Nm  ")).map(clean).unwrap_or_else(||"图案".into());
            let mut s=Spec::swatch(fill::Swatch::new(label,tile.size));
            if let Some(Material::Pattern(p))=&mut s.fill{p.linked=flag(&f,"Lnkd",true);}
            let [x,y]=coords(&f,"phase");
            s.translate(x,y);
            s.scale_angle(f64::from(tile.size[0])*amount(&f,"Scl ",1.),number(&f,"Angl",0.));
            s.validate()?;
            (s,Some(tile))
        }
        _=>return Err(INVALID.into()),
    })
}
type Native<'a>=Option<([u8;4],&'a [u8])>;
fn restore<'a>(doc:&Document,l:&Layer,raw:&[u8],native:Native<'_>,pool:&'a Pool,b:&Budget<'_>)->Res<(Spec,Option<&'a Tile>)>{
    if raw.len()<72||!raw.starts_with(b"MFI1")||raw.len()>MAX+41||raw.len()>b.free/8{return Err(STALE.into());}
    let len=u32::from_be_bytes(raw[4..8].try_into().map_err(|_|STALE)?)as usize;
    if !(32..=MAX).contains(&len){return Err(STALE.into());}
    let data=raw.get(40..40+len).ok_or(STALE)?;
    if raw[8..40]!=crate::object::seal(l,doc.dimensions(),doc.depth,data,b.ctx)?{return Err(STALE.into());}
    let spec=Spec::from_value(serde_json::from_slice(&data[32..]).map_err(|_|STALE)?)?;
    let (id,tile)=if let Some(Material::Pattern(p))=&spec.fill{
        if p.tile.data.is_some()||p.tile.attachment.is_some(){return Err(STALE.into());}
        let tile=pool.by_id(&p.tile.id).filter(|t|t.size==p.tile.size()).ok_or(STALE)?;
        (p.tile.id.as_str(),Some(tile))
    }else{("",None)};
    if data[..32]!=signature(native,id,pool)?{return Err(STALE.into());}
    Ok((spec,tile))
}
pub(super) fn decode(doc:&mut Document,l:&mut Layer,records:&Blocks,pool:&Pool,b:&mut Budget<'_>)->Res<()>{
    if l.group||mousedraw_canvas::effect::protected(l){return Err(INVALID.into());}
    let mut native=None;
    for k in [*b"PtFl",*b"GdFl",*b"SoCo"]{
        if let Some(raw)=records.get(&k)&&native.replace((k,raw.as_ref())).is_some(){return Err(INVALID.into());}
    }
    let mut exact=None;
    if let Some(raw)=records.get(b"mDfi"){
        match restore(doc,l,raw,native,pool,b){
            Ok(v)=>exact=Some(v),
            Err(_)=>{b.ctx.checkpoint()?;b.preserve(STALE);}
        }
    }
    let (mut spec,tile)=match exact{
        Some(v)=>v,
        None=>{
            let (key,body)=native.ok_or(INVALID)?;
            from_native(key,body,pool,doc.dimensions(),b)?
        }
    };
    let mut work=Work::new(b.ctx,b.free);
    if l.pixels.is_empty()&&l.metadata.remove("psd.fill.noPixels").is_some(){
        let bytes=u64::from(doc.width)*u64::from(doc.height)*8;
        b.charge(bytes)?;
        l.pixels=fill::draw(doc.dimensions(),doc.depth,&spec,tile.map(|t|&t.pixels),&mut work)?;
    }
    if let Some(t)=tile{fill::embed(doc,&mut spec,&t.pixels,&mut work)?;}
    fill::save(l,&spec)?;
    b.free=work.remaining();
    Ok(())
}
