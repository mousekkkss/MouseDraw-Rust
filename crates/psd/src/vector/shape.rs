//! A Photoshop shape uses a path as its own geometry. It must not be
//! multiplied into the compatibility pixels as a second alpha mask.
use super::*;
use descriptor::{self as desc,Field,Fields};
use path::{Align,Cap,Dash,Fill,Join};
use mousedraw_canvas::effect;
mod paint;

pub(crate) const PARTIAL:&str="复合笔触、特殊填充、箭头或带独立矢量蒙版的形状已保留像素，精确编辑请使用 MDS";
const UNREADABLE:&str="部分 Photoshop 形状无法完整编辑，已保留兼容像素与可用的原始记录";
const FOREIGN:&str="已按 Photoshop 路径与描边参数恢复可编辑形状，重新投影时边缘可能略有不同";
const KEYS:[[u8;4];4]=[*b"vsms",*b"vscg",*b"vstk",*b"vogk"];

fn solid(color:[u16;3])->Fields{Fields::from([("Clr ".into(),styles::rgb(color))])}
fn add_descriptor(data:&mut Vec<u8>,class:&str,fields:&Fields){
    desc::write(data,class,fields);
    if data.len()%2==1{data.push(0);}
}
fn widths(c:&Curve)->Vec<Field>{
    let s=&c.style;
    if s.dash==Dash::Solid&&s.extra.is_empty(){return vec![];}
    let start=if s.dash==Dash::Dot{0.}else{s.length};
    [start,s.gap].into_iter().chain(s.extra.iter().copied()).map(|n|Field::Unit(*b"#Nne",n)).collect()
}
fn stroke(c:&Curve,dpi:f64)->Fields{
    let s=&c.style;
    let cap=match if s.dash==Dash::Dot{Cap::Round}else{s.cap}{
        Cap::Butt=>"strokeStyleButtCap",Cap::Square=>"strokeStyleSquareCap",Cap::Round=>"strokeStyleRoundCap",
    };
    let join=match s.join{
        Join::Miter=>"strokeStyleMiterJoin",Join::Bevel=>"strokeStyleBevelJoin",Join::Round=>"strokeStyleRoundJoin",
    };
    let align=match if c.closed{s.align}else{Align::Center}{
        Align::Center=>"strokeStyleAlignCenter",Align::Inside=>"strokeStyleAlignInside",Align::Outside=>"strokeStyleAlignOutside",
    };
    let rgb=path::exact(&c.color,s.stroke16);
    Fields::from([
        ("strokeStyleVersion".into(),Field::Int(2)),
        ("strokeEnabled".into(),Field::Bool(c.stroked)),
        ("fillEnabled".into(),Field::Bool(c.filled)),
        ("strokeStyleLineWidth".into(),Field::Unit(*b"#Pxl",c.width)),
        ("strokeStyleLineDashOffset".into(),Field::Unit(*b"#Pxl",s.offset*c.width)),
        ("strokeStyleMiterLimit".into(),Field::Real(8.)),
        ("strokeStyleLineCapType".into(),Field::choice("strokeStyleLineCapType",cap)),
        ("strokeStyleLineJoinType".into(),Field::choice("strokeStyleLineJoinType",join)),
        ("strokeStyleLineAlignment".into(),Field::choice("strokeStyleLineAlignment",align)),
        ("strokeStyleScaleLock".into(),Field::Bool(false)),
        ("strokeStyleStrokeAdjust".into(),Field::Bool(false)),
        ("strokeStyleLineDashSet".into(),Field::List(widths(c))),
        ("strokeStyleBlendMode".into(),Field::choice("BlnM","Nrml")),
        ("strokeStyleOpacity".into(),Field::Unit(*b"#Prc",if c.stroked{100.*c.opacity}else{100.})),
        ("strokeStyleContent".into(),Field::Object("solidColorLayer".into(),solid(rgb))),
        ("strokeStyleResolution".into(),Field::Real(dpi)),
    ])
}

fn checksum(parts:[&[u8];4])->[u8;32]{
    let mut hash=Sha256::new();
    hash.update(b"MDH1");
    for (key,data) in KEYS.into_iter().zip(parts){
        if data.is_empty(){continue;}
        hash.update(key);
        hash.update((data.len()as u32).to_be_bytes());
        hash.update(data);
    }
    hash.finalize().into()
}
fn compatible(c:&Curve)->bool{
    (c.opacity==1.||!c.stroked||!c.filled)&&(c.stroked||c.filled)&&(c.closed||!c.filled)
        &&(!c.filled||matches!(c.style.ink,Fill::Solid|Fill::Linear|Fill::Radial))
        &&(!c.stroked||(c.style.arrow.is_none()&&!c.rest.contains_key("mousedrawWidth")))
}
fn same_ink(a:&Curve,b:&Curve)->bool{
    if a.stroked!=b.stroked||a.filled!=b.filled||a.opacity!=1.||b.opacity!=1.{return false;}
    if a.filled&&(a.style.ink!=Fill::Solid||b.style.ink!=Fill::Solid){return false;}
    if a.filled&&path::exact(&a.fill,a.style.fill16)!=path::exact(&b.fill,b.style.fill16){return false;}
    if !a.stroked{return true;}
    let (x,y)=(&a.style,&b.style);
    a.width==b.width&&path::exact(&a.color,x.stroke16)==path::exact(&b.color,y.stroke16)
        &&x.align==y.align&&x.dash==y.dash&&x.cap==y.cap&&x.join==y.join
        &&x.offset==y.offset&&x.length==y.length&&x.gap==y.gap&&x.extra==y.extra
        &&x.op.unwrap_or_default()==Op::Add&&y.op.unwrap_or_default()==Op::Add
}
pub(crate) fn plan(l:&Layer,doc:&Document,exact:&mut Vec<u8>,free:usize)->Option<Vec<extra::Block>>{
    if l.group||effect::has_stack(l)||effect::gradient(l)||effect::adjustment(l)
        ||mousedraw_typography::is_text(l)||exact.len()+36>object::CAP
        ||l.metadata.get(path::ROW)?.len().saturating_mul(36)>free{return None;}
    let mut paths=path::layer_vector(l).ok()??;
    if paths.ink||!paths.items.iter().all(compatible){return None;}
    let c=paths.items.first()?;
    if !paths.items.iter().skip(1).all(|item|same_ink(c,item)){return None;}
    let color=paint::encode(c);
    let mut pen=Vec::new();
    let dpi=f64::from(doc.dpi).clamp(1.,100000.);
    add_descriptor(&mut pen,"strokeStyle",&stroke(c,dpi));
    let controls=origin::tag(&paths,dpi);
    for c in &mut paths.items{c.opacity=1.;}
    let data=encode_records(&Mask::new(paths),doc.dimensions(),true,false)?;
    if data.len()+color.len()+pen.len()+controls.len()>object::CAP{return None;}
    let mut wrapped=b"MDH1".to_vec();
    wrapped.extend_from_slice(&checksum([&data,&color,&pen,&controls]));
    wrapped.append(exact);
    *exact=wrapped;
    Some(KEYS.into_iter().zip([data,color,pen,controls]).filter(|(_,raw)|!raw.is_empty()).collect())
}
pub(crate) fn owns(key:&[u8;4])->bool{matches!(key,b"vsms"|b"vmsk"|b"vstk"|b"vscg"|b"vogk"|b"vowv")}
pub(crate) fn present(blocks:&[extra::Block])->bool{
    blocks.iter().any(|(k,_)|k==b"vscg")||
        blocks.iter().any(|(k,_)|k==b"vstk")&&!blocks.iter().any(|(k,_)|matches!(k,b"SoCo"|b"GdFl"|b"PtFl"))
}

fn distance(value:&Field,resolution:f64)->Option<f64>{
    Some(match value{
        Field::Real(n)=>*n,Field::Int(n)=>f64::from(*n),
        Field::Unit(b,n)if b==b"#Pxl"||b==b"#Nne"=>*n,
        Field::Unit(b,n)if b==b"#Pnt"=>*n*resolution/72.,
        Field::Unit(b,n)if b==b"#Mlm"=>*n*resolution/25.4,
        Field::Unit(b,n)if b==b"#In "=>*n*resolution,
        _=>return None,
    })
}
fn dashes(style:&mut path::Style,v:&Fields,width:f64,res:f64)->Option<()>{
    let Some(Field::List(values))=v.get("strokeStyleLineDashSet")else{return Some(());};
    if values.is_empty(){return Some(());}
    if values.len()>66{return None;}
    let mut numbers=Vec::with_capacity(values.len().max(2));
    for entry in values{
        let value=distance(entry,res)?;
        numbers.push(if matches!(entry,Field::Unit(k,_)if k!=b"#Nne"){value/width}else{value});
    }
    if numbers.len()==1{numbers.push(numbers[0]);}
    style.length=numbers[0];style.gap=numbers[1];style.extra=numbers.split_off(2);
    style.dash=if style.length==0.&&style.cap==Cap::Round{Dash::Dot}else{Dash::Dash};
    Some(())
}
fn bool_field(f:&Fields,key:&str,default:bool)->Option<bool>{
    match f.get(key){Some(Field::Bool(v))=>Some(*v),None=>Some(default),_=>None}
}
fn outlines(data:&[u8],size:[u32;2],color:&[u8],pen:&[u8])->Option<Paths>{
    let m=decode_records(data,size,true)?;
    if !m.enabled{return None;}
    let mut paths=m.vector;
    let (_,v)=desc::Reader::new(pen).descriptor()?;
    let stroked=bool_field(&v,"strokeEnabled",false)?;
    let filled=bool_field(&v,"fillEnabled",true)?;
    if !stroked&&!filled{return None;}
    let mut s=path::Style::default();
    let mut opacity=if filled{paint::decode(color,&mut s)?}else{1.};
    if paths.items.len()>1&&(s.ink!=Fill::Solid||opacity!=1.){return None;}
    let mut width=1.;
    if stroked{
        let alpha=desc::number(&v,"strokeStyleOpacity",100.)?/100.;
        if desc::get(&v,"strokeStyleBlendMode").is_some_and(|k|!matches!(k,"Nrml"|"normal"))
            ||filled&&(opacity!=1.||alpha!=1.)||paths.items.len()>1&&alpha!=1.{return None;}
        opacity=alpha;
        let res=desc::number(&v,"strokeStyleResolution",72.)?;
        if !(1.0..=100000.).contains(&res){return None;}
        width=distance(v.get("strokeStyleLineWidth")?,res)?;
        if !(0.1..=2400.).contains(&width){return None;}
        s.stroke16=Some(styles::color(styles::object(&v,"strokeStyleContent")?,"Clr ")?);
        s.cap=match desc::get(&v,"strokeStyleLineCapType")?{
            "strokeStyleButtCap"=>Cap::Butt,"strokeStyleSquareCap"=>Cap::Square,"strokeStyleRoundCap"=>Cap::Round,
            _=>return None,
        };
        s.join=match desc::get(&v,"strokeStyleLineJoinType")?{
            "strokeStyleMiterJoin"=>Join::Miter,"strokeStyleBevelJoin"=>Join::Bevel,"strokeStyleRoundJoin"=>Join::Round,
            _=>return None,
        };
        s.align=match desc::get(&v,"strokeStyleLineAlignment")?{
            "strokeStyleAlignCenter"=>Align::Center,"strokeStyleAlignInside"=>Align::Inside,"strokeStyleAlignOutside"=>Align::Outside,
            _=>return None,
        };
        if let Some(n)=v.get("strokeStyleLineDashOffset"){
            s.offset=if matches!(n,Field::Unit(k,_)if k==b"#Nne"){distance(n,res)?}else{distance(n,res)?/width};
        }
        dashes(&mut s,&v,width,res)?;
    }
    for c in &mut paths.items{
        if !c.closed&&filled{return None;}
        c.stroked=stroked;c.filled=filled;c.width=width;
        c.opacity=opacity;
        if let Some(rgb)=s.fill16{c.fill=path::hex(rgb);}
        if let Some(rgb)=s.stroke16{c.color=path::hex(rgb);}
        let (op,rule)=(c.style.op,c.style.rule);
        c.style=s.clone();c.style.op=op;c.style.rule=rule;
    }
    paths.validate().ok()?;
    Some(paths)
}

fn unpack(l:&mut Layer,size:[u32;2],depth:Depth,parts:[&[u8];4],private:Option<&[u8]>,missing:bool,b:&mut Budget<'_>)->Res<()>{
    let total=parts.iter().map(|data|data.len()).sum::<usize>();
    if total>object::CAP||total.saturating_mul(36)>b.free{return Err(LIMIT.into());}
    let mut candidate=l.clone();
    let mut loaded=false;
    if let Some(data)=private{
        if data.len()>36&&data.starts_with(b"MDH1")&&data[4..36]==checksum(parts){
            // The public descriptors match. A failed pixel seal here means
            // another editor changed the drawing, not just the path recipe.
            object::restore(&mut candidate,size,depth,&data[36..],b.free,b.ctx)?;
            if mousedraw_typography::is_text(&candidate)||path::layer_vector(&candidate)?.is_none(){
                return Err(object::STALE.into());
            }
            loaded=true;
        }else{b.warn(object::STALE);}
    }
    if !loaded{
        let mut paths=outlines(parts[0],size,parts[1],parts[2]).ok_or(UNREADABLE)?;
        origin::read(&mut paths,parts[3],size);
        path::put_layer_vector(&mut candidate,Some(&paths))?;
    }
    let len=candidate.metadata.get(path::ROW).map_or(0,|row|row.len());
    if len>object::CAP||len.saturating_mul(8)>b.free{return Err(LIMIT.into());}
    let mut charge=len+256;
    if missing{
        let v=path::layer_vector(&candidate)?.ok_or(UNREADABLE)?;
        let mut pixels=path::project(&v,size,path::Work::new(b.ctx,b.free/3))?;
        if depth==Depth::Eight{
            let coords:Vec<_>=pixels.iter().map(|(k,_)|k).collect();
            for [cx,cy] in coords{
                b.ctx.checkpoint()?;
                let (x,y)=(cx*tiles::EDGE,cy*tiles::EDGE);
                for row in y..(y+tiles::EDGE).min(size[1]){
                    for px in pixels.row_mut(x,row,size[0]){*px=px.map(|v|word(byte(v)));}
                }
            }
        }
        charge+=pixels.len()*(tiles::BYTES+512);
        candidate.pixels=pixels;
    }
    b.claim(charge)?;
    if !loaded{b.preserve(FOREIGN);}
    *l=candidate;
    Ok(())
}

pub(crate) fn restore(doc:&Document,l:&mut Layer,source:&mut Source,blocks:&mut Vec<extra::Block>,private:Option<&[u8]>,missing:bool,b:&mut Budget<'_>)->Res<()>{
    let Some(native)=source.native.take()else{b.preserve(UNREADABLE);return Ok(());};
    let locate=|tag:&[u8;4]|blocks.iter().find(|(k,_)|k==tag).map_or(&[][..],|(_,v)|v.as_slice());
    let parts=[native.as_slice(),locate(b"vscg"),locate(b"vstk"),locate(b"vogk")];
    let result=if source.density.unwrap_or(255)==255&&source.feather==0.{
        unpack(l,doc.dimensions(),doc.depth,parts,private,missing,b)
    }else{Err(UNREADABLE.into())};
    if result.is_ok()||result.as_ref().is_err_and(|e|e.0==object::STALE){
        if result.is_err(){
            b.ctx.checkpoint()?;
            b.preserve(object::STALE);
        }
        b.free+=native.len()+512;
        blocks.retain(|(k,data)|{
            if !owns(k){return true;}
            b.free+=data.len()+512;
            false
        });
    }else{
        b.ctx.checkpoint()?;
        b.preserve(UNREADABLE);
        if blocks.len()<128{blocks.push((*b"vsms",native));}
    }
    Ok(())
}
