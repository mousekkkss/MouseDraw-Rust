use super::*;
use base64::{Engine,engine::general_purpose::STANDARD};
use flate2::{Compression,bufread::ZlibDecoder,write::ZlibEncoder};
use mousedraw_canvas::{Coord,EDGE,MAX_SIDE};
use mousedraw_selection::{self as s,Channel,Input,Component,Source,Mode,Shape,Modify,Corner};
use serde_json::json;
use std::io::{Read,Write};

const LIMIT:&str="动作选区过大，请改用存储选区";
const BAD:&str="动作选区的范围或压缩数据无效";

/// The legacy alpha representation stores all high bytes before all low
/// bytes. Omitting the second plane is lossless only for exact multiples of 257.
pub fn store_mask(mask:&Selection,budget:usize,ctx:&Context)->Result<Value>{
    ctx.checkpoint()?;
    let [x,y,x1,y1]=mask.bounds().unwrap_or([0,0,1,1]);
    let [width,height]=mask.size();
    let (w,h)=(x1-x,y1-y);
    let count=(w as usize).checked_mul(h as usize).ok_or(LIMIT)?;
    if count>budget/4||count>64<<20{return Err(LIMIT.into());}
    let mut data=vec![0u8;count*2];
    let mut deep=false;
    for row in y..y1{
        if (row-y).is_multiple_of(16){ctx.checkpoint()?;}
        let mut col=x;
        while col<x1{
            let span=mask.row(col,row);
            let n=span.len().min((x1-col)as usize);
            if n==0{return Err(BAD.into());}
            let start=(row-y)as usize*w as usize+(col-x)as usize;
            for (j,&alpha) in span[..n].iter().enumerate(){
                let [hi,lo]=alpha.to_be_bytes();
                data[start+j]=hi;data[count+start+j]=lo;
                deep|=hi!=lo;
            }
            col+=n as u32;
        }
    }
    let mut encoder=ZlibEncoder::new(Vec::new(),Compression::fast());
    for slab in data[..if deep{count*2}else{count}].chunks(65536){
        ctx.checkpoint()?;
        encoder.write_all(slab).map_err(|_|LIMIT)?;
        if encoder.get_ref().len()>4_500_000{return Err(LIMIT.into());}
    }
    let compressed=encoder.finish().map_err(|_|LIMIT)?;
    if compressed.len()>4_500_000{return Err(LIMIT.into());}
    let mut v=json!({"width":width,"height":height,"area":{"x":x,"y":y,"w":w,"h":h},"alpha":STANDARD.encode(compressed)});
    if deep{v["depth"]=16.into();}
    Ok(v)
}

fn integer(v:&Value,k:&str)->Result<u32>{
    v[k].as_u64().filter(|&x|x<=MAX_SIDE as u64).map(|x|x as u32).ok_or_else(||BAD.into())
}
pub(super) fn decode(v:&Value,size:Coord,w:s::Work<'_>)->Result<Selection>{
    let (sw,sh)=(integer(v,"width")?,integer(v,"height")?);
    let r=&v["area"];
    let (x,y)=(integer(r,"x")?,integer(r,"y")?);
    let (rw,rh)=(integer(r,"w")?,integer(r,"h")?);
    if rw==0||rh==0||x+rw>sw||y+rh>sh||!(v["depth"].is_null()||v["depth"]==16){
        return Err(BAD.into());
    }
    let deep=v["depth"]==16;
    let count=(rw as usize).checked_mul(rh as usize).ok_or(BAD)?;
    let expected=count.checked_mul(if deep{2}else{1}).ok_or(BAD)?;
    let encoded=field(v,"alpha");
    if encoded.len()>6_000_000||expected>128<<20{return Err(LIMIT.into());}
    let [dw,dh]=size;
    let sx=dw as f64/sw as f64;
    let sy=dh as f64/sh as f64;
    let lo=[((x as f64-0.5)*sx).floor() as u32,((y as f64-0.5)*sy).floor() as u32];
    let hi=[dw.min((((x+rw)as f64+0.5)*sx).ceil() as u32),dh.min((((y+rh)as f64+0.5)*sy).ceil() as u32)];
    let pages=(hi[0].div_ceil(EDGE)-lo[0]/EDGE) as usize*(hi[1].div_ceil(EDGE)-lo[1]/EDGE) as usize;
    w.reserve(expected+encoded.len())?.reserve(pages.saturating_mul(s::PAGE_BYTES+96))?;
    let compressed=STANDARD.decode(encoded).map_err(|_|BAD)?;
    let mut decoder=ZlibDecoder::new(&compressed[..]);
    let mut data=vec![0;expected];
    for slab in data.chunks_mut(65536){w.check()?;decoder.read_exact(slab).map_err(|_|BAD)?;}
    if decoder.read(&mut [0]).map_err(|_|BAD)?!=0||decoder.total_in()!=compressed.len()as u64{return Err(BAD.into());}
    let pixel=|i:i32,j:i32|{
        if i<0||j<0||i>=rw as i32||j>=rh as i32{return 0.;}
        let n=j as usize*rw as usize+i as usize;
        u16::from_be_bytes([data[n],if deep{data[n+count]}else{data[n]}]) as f64
    };
    let mut result=Selection::new(size,0);
    for row in lo[1]..hi[1]{
        if (row-lo[1]).is_multiple_of(8){w.check()?;}
        let yy=(row as f64+0.5)/sy-y as f64-0.5;
        let j=yy.floor() as i32;
        let b=yy-j as f64;
        let mut col=lo[0];
        while col<hi[0]{
            let dst=result.row_mut(col,row);
            let take=dst.len().min((hi[0]-col)as usize);
            for (k,value) in dst[..take].iter_mut().enumerate(){
                let xx=(col as f64+k as f64+0.5)/sx-x as f64-0.5;
                let i=xx.floor()as i32;
                let a=xx-i as f64;
                let top=pixel(i,j)*(1.-a)+pixel(i+1,j)*a;
                let bottom=pixel(i,j+1)*(1.-a)+pixel(i+1,j+1)*a;
                *value=(top*(1.-b)+bottom*b).round() as u16;
            }
            col+=take as u32;
        }
    }
    result.trim();Ok(result)
}
fn mode(v:&Value)->Result<Mode>{
    Ok(match field(v,"mode"){
        "replace"|""=>Mode::Replace,"add"=>Mode::Add,"subtract"=>Mode::Subtract,"intersect"=>Mode::Intersect,
        _=>return Err("选区组合方式无效".into()),
    })
}
fn shape(v:&Value,size:Coord,w:s::Work<'_>)->Result<Selection>{
    let list=v["points"].as_array().filter(|a|(2..=8192).contains(&a.len())).ok_or("选区控制点数量无效")?;
    let mut points=Vec::with_capacity(list.len());
    for p in list{
        let mut xy=[num(p,"x",-65536.,131072.)? as f32,num(p,"y",-65536.,131072.)? as f32];
        if flag(v,"percent",false){for i in 0..2{xy[i]*=size[i]as f32/100.;}}
        points.push(xy);
    }
    let (a,b)=(points[0],points[1]);
    let shape=match field(v,"shape"){
        "rect"=>Shape::Rect{a,b,radius:v["radius"].as_f64().unwrap_or(0.).clamp(0.,65536.) as f32},
        "ellipse"=>Shape::Ellipse{a,b},"polygon" if points.len()>=3=>Shape::Polygon(points),
        _=>return Err("选区图形无效".into())
    };
    let mask=s::rasterize(size,&shape,flag(v,"antialias",true),w)?;
    if v["feather"].as_f64().unwrap_or(0.)>0.{
        s::modify(&mask,Modify::Feather,num(v,"feather",0.,2048.)? as f32,false,Corner::Sharp,w.reserve(mask.bytes())?)
    }else{Ok(mask)}
}
fn named_channel(d:&Document,v:&Value)->Result<Option<Channel>>{
    let name=field(v,"name");
    let mut matching=s::channels(d)?.into_iter().filter(|c|c.name==name);
    let channel=matching.next();
    if flag(v,"unique",false)&&(channel.is_none()||matching.next().is_some()){
        return Err("请检查所需通道是否存在且名称唯一".into());
    }
    Ok(channel)
}
fn from_source(d:&Document,v:&Value,w:s::Work<'_>)->Result<Selection>{
    let mut input=match field(v,"source"){
        "layer"=>Input::new(Source::Layer(target(d,&v["target"])?),Component::Alpha),
        "mask"=>Input::new(Source::Mask(target(d,&v["target"])?),Component::Alpha),
        "component"=>Input::new(if flag(v,"visible",false){Source::Visible}else{Source::Merged},match v["component"].as_i64(){
            Some(0)=>Component::Red,Some(1)=>Component::Green,Some(2)=>Component::Blue,
            Some(3)=>Component::Alpha,_=>Component::Luma,
        }),
        "stored"=>{
            let ch=named_channel(d,v)?.ok_or("未找到存储的选区")?;
            Input::new(Source::Channel(ch.plane),Component::Alpha)
        }
        "alpha"=>return decode(&v["area"],d.dimensions(),w),
        "current"=>Input::new(Source::Selection,Component::Alpha),
        "group"=>{
            let id=target(d,&v["target"])?;
            if !d.layer(id).is_some_and(|l|l.group){return Err("请选择图层组".into());}
            let mut part=d.clone();
            part.layers.retain(|l|d.inside(l.id,id)&&l.id!=id);
            for l in &mut part.layers{if l.parent==Some(id){l.parent=None;}}
            part.paper=None;
            part.active=part.layers.first().ok_or("图层组为空")?.id;
            part.edit_mask=false;
            return s::extract(&part,Input::new(Source::Merged,Component::Alpha),false,w)
        }
        _=>return Err("选区来源无效".into())
    };
    input.invert=flag(v,"inverse",false);
    if flag(v,"associated",false){
        input.component=match v["component"].as_i64(){
            Some(0)=>Component::Red,Some(1)=>Component::Green,Some(2)=>Component::Blue,
            Some(3)=>Component::Alpha,_=>Component::Luma,
        };
    }
    s::extract(d,input,flag(v,"associated",false),w)
}

impl Playback{
    pub(super) fn selection(&mut self,op:&Value,ctx:&Context,budget:usize)->Result<()>{
        let d=&mut self.doc;
        let w=s::Work::new(ctx,budget);
        let selected=||d.selection.as_ref().ok_or("请先建立选区");
        let size=d.dimensions();
        let mask=match field(op,"kind"){
            "selection"|"region"=>{
                let mask=if field(op,"kind")=="region"{shape(op,size,w)?}else{from_source(d,op,w)?};
                let how=mode(op)?;
                if how==Mode::Replace{mask}else{s::combine(d.selection.as_ref(),&mask,how,w.reserve(mask.bytes())?)?}
            }
            "saveSelection"=>{
                let mask=selected()?;
                let name=crate::clean(field(op,"name"),"选区",120);
                if flag(op,"layerMask",false){
                    let id=target(d,&op["target"])?;
                    if !d.editable(id){return Err("请先解除图层锁定".into());}
                    let how=mode(op)?;
                    let result=if how!=Mode::Replace&&d.layer(id).is_some_and(|l|l.mask.is_some()){
                        let old=s::extract(d,Input::new(Source::Mask(id),Component::Alpha),false,w)?;
                        s::combine(Some(&old),mask,how,w.reserve(old.bytes())?)?
                    }else{mask.clone()};
                    w.reserve(result.bytes().saturating_mul(5))?;
                    result.install_mask(d.layer_mut(id).ok_or("未找到目标图层")?);
                }else if flag(op,"replace",false)&&let Some(ch)=named_channel(d,op)?{
                    let old=s::extract(d,Input::new(Source::Channel(ch.plane),Component::Alpha),false,w)?;
                    let out=s::combine(Some(&old),mask,mode(op)?,w.reserve(old.bytes())?)?;
                    let pixels=s::channel_tiles(&out,w.reserve(old.bytes()+out.bytes())?)?;
                    s::set_pixels(d,&ch.id,pixels)?;
                }else{
                    let pixels=s::channel_tiles(mask,w)?;
                    s::add_channel(d,Channel::new(name),pixels)?;
                }
                return Ok(())
            }
            "moveSelection"=>{
                let mask=selected()?;
                let center=if flag(op,"centered",false){
                    let [l,t,r,b]=mask.bounds().ok_or("选区为空")?;
                    [(l+r) as f32*0.5,(t+b) as f32*0.5]
                }else if op["center"].is_null(){[0.;2]}else{
                    serde_json::from_value(op["center"].clone()).map_err(|_|"选区中心无效")?
                };
                let scale=|key:&str|->Result<f32>{
                    if op[key].is_null(){Ok(1.)}else{Ok(num(op,key,-320.,320.)? as f32)}
                };
                s::transform(mask,s::Transform{
                    center,scale:[scale("sx")?,scale("sy")?],radians:op["angle"].as_f64().unwrap_or(0.).to_radians() as f32,
                    offset:[num(op,"x",-65536.,65536.)? as f32,num(op,"y",-65536.,65536.)? as f32],
                },w)?
            }
            "modify"=>{
                let how=match field(op,"mode"){
                    "expand"=>Modify::Expand,"contract"=>Modify::Contract,"border"=>Modify::Border,
                    "smooth"=>Modify::Smooth,"feather"=>Modify::Feather,_=>return Err("未知选区操作".into())
                };
                let corner=if field(op,"corner")=="round"{Corner::Round}else{Corner::Sharp};
                s::modify(selected()?,how,num(op,"amount",0.,2048.)? as f32,flag(op,"keep",false),corner,w)?
            }
            "match"=>s::similar(d,s::Match{
                source:if flag(op,"visible",false){Source::Visible}else if flag(op,"all",false){Source::Merged}else{Source::Layer(d.active)},
                tolerance:num(op,"tolerance",0.,255.)? as f32,contiguous:flag(op,"connected",true),
                diagonal:flag(op,"diagonal",false),antialias:flag(op,"antialias",true),
                sample_radius:op["sampleRadius"].as_f64().unwrap_or(0.).clamp(0.,50.).round() as u8,
                gap:op["gap"].as_f64().unwrap_or(0.).clamp(0.,32.).round() as u8,
            },w)?,
            "stroke"=>{
                let original=selected()?.clone();
                let width=num(op,"width",1.,1024.)? as f32;
                let corner=if flag(op,"rounded",true){Corner::Round}else{Corner::Sharp};
                let mode=match field(op,"side"){
                    "inside"=>Modify::Contract,"outside"=>Modify::Expand,"center"=>Modify::Border,
                    _=>return Err("描边位置无效".into())
                };
                let edge=s::modify(&original,mode,width,false,corner,w)?;
                let band=match mode{
                    Modify::Contract=>s::combine(Some(&original),&edge,Mode::Subtract,w.reserve(edge.bytes())?)?,
                    Modify::Expand=>s::combine(Some(&edge),&original,Mode::Subtract,w.reserve(edge.bytes())?)?,
                    _=>edge,
                };
                let remaining=w.reserve(band.bytes())?.budget;
                if flag(op,"layer",false){edits::insert_layer(d,Layer::empty(0,"描边"))?;}
                d.selection=Some(band);
                edits::fill(d,Pass{opacity:unit(op,"opacity")?,blend:blend(op)?,preserve_alpha:flag(op,"preserve",false),
                    ..Pass::solid(color(op)?)},&mut Work::new(ctx,remaining))?;
                d.selection=Some(original);
                return Ok(())
            }
            _=>return Err("选区操作无效".into()),
        };
        let clear_empty=field(op,"kind")=="modify"||field(op,"kind")=="region"&&mode(op)?==Mode::Replace;
        d.selection=if clear_empty&&mask.bounds().is_none(){None}else{Some(mask)};
        Ok(())
    }
}
