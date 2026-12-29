use super::*;
use extra::Border;
use mousedraw_canvas::EDGE;
use serde_json::Value;
use std::collections::BTreeSet;

fn channels(doc:&Document)->Res<Vec<(String,&Tiles)>>{
    let mut output=vec![];
    if let Some(text)=doc.metadata.get(CHANNELS_KEY){
        if text.len()>1<<20{return Err(BAD.into());}
        let list:Value=serde_json::from_str(text).map_err(|_|BAD)?;
        for entry in list.as_array().ok_or(BAD)?{
            let name=entry["name"].as_str().ok_or(BAD)?;
            let key=entry["plane"].as_str().ok_or(BAD)?;
            output.push((name.to_owned(),doc.planes.get(key).ok_or("附加通道的像素面不存在")?));
        }
    }else if let Some(text)=doc.metadata.get("mds1.root")&&text.len()<=16<<20{
        let root:Value=serde_json::from_str(text).map_err(|_|BAD)?;
        if let Some(list)=root["channels"].as_array(){
            for item in list{
                let plane=format!("mds1.plane.{}",item["mask"].as_u64().ok_or(BAD)?);
                let name=item["name"].as_str().unwrap_or("Alpha");
                output.push((name.into(),doc.planes.get(&plane).ok_or("旧工程附加通道的像素面不存在")?));
            }
        }
    }
    if output.len()>52{return Err("PSD 附加通道数量超限，请保留 MDS 工程".into());}
    Ok(output)
}

struct Channel<'a>{
    id:i16,
    pos:u64,
    extra:Option<Border<'a>>,
}
struct Part<'a>{
    layer:Option<&'a Layer>,
    section:u32,
    paper:Option<Color>,
    id:u32,
    rect:Bounds,
    mask:Option<Bounds>,
    channels:Vec<Channel<'a>>,
    tags:Vec<String>,
}
fn bounds(t:&Tiles,h:Header)->Res<Bounds>{
    let mut r=Bounds::default();
    for ([x,y],_) in t.iter(){
        let next=Bounds{x:(x*EDGE) as i32,y:(y*EDGE) as i32,w:EDGE,h:EDGE};
        r=r.union(next)?;
    }
    Ok(r.intersect(h.rectangle()))
}
fn order<'a>(doc:&'a Document,parent:Option<u64>,out:&mut Vec<Option<&'a Layer>>){
    for l in doc.layers.iter().filter(|l|l.parent==parent){
        if l.group{
            out.push(None);
            order(doc,Some(l.id),out);
        }
        out.push(Some(l));
    }
}
fn plan<'a>(doc:&'a Document,h:Header,b:&mut Budget<'_>)->Res<Vec<Part<'a>>>{
    let mut layout=Vec::with_capacity(1+doc.layers.len()*2);
    if doc.paper.is_some(){layout.push(None);}
    order(doc,None,&mut layout);
    let mut ids=doc.layers.iter().filter_map(|l|u32::try_from(l.id).ok()).collect::<BTreeSet<_>>();
    let mut next=1u32;
    let mut out=vec![];
    for (i,layer) in layout.into_iter().enumerate(){
        b.ctx.checkpoint()?;
        let paper=if i==0{doc.paper}else{None};
        let mut p=Part{layer,section:0,paper,id:0,rect:Bounds::default(),mask:None,channels:vec![],tags:vec![]};
        if let Some(l)=layer{
            if l.group{p.section=if l.expanded{1}else{2};}else{p.rect=bounds(&l.pixels,h)?;}
            if let Some(t)=&l.mask{
                let mut r=bounds(t,h)?;
                // Some applications drop a zero-sized user mask.
                if r.empty(){r=Bounds{x:0,y:0,w:1,h:1};}
                p.mask=Some(r);
            }
            if let Ok(id)=u32::try_from(l.id){p.id=id;}
            p.tags=extra::reusable(doc,l,b)?;
            if l.metadata.contains_key("mds1.row")&&let Some(info)=l.metadata.get("mds1.row")
                &&["\"adjustment\"","\"smart\"","\"text\"","\"style\"","\"vector\""].iter().any(|k|info.contains(k)){
                b.warn("部分旧工程对象仅按已有像素写出，编辑参数请保留在 MDS 正本中");
            }
        }else if paper.is_some(){p.rect=h.rectangle();}
        else{p.section=3;}
        if p.id==0{
            while !ids.insert(next){next+=1;}
            p.id=next;next+=1;
        }
        for id in [-1,0,1,2,-2]{
            if id==-2&&p.mask.is_none(){continue;}
            let extra=if let Some(l)=layer&&(!l.group||id==-2){Border::load(doc,l,id,b)?}else{None};
            if let Some(border)=&extra{
                if id==-2{p.mask=Some(p.mask.ok_or(BAD)?.union(border.rect)?);}
                else{p.rect=p.rect.union(border.rect)?;}
            }
            p.channels.push(Channel{id,pos:0,extra});
        }
        out.push(p);
    }
    Ok(out)
}
fn resources<W:Write+Seek>(w:&mut Output<W>,doc:&Document,layers:&[Part<'_>],extras:&[(String,&Tiles)])->Res<()>{
    let dpi=(f64::from(doc.dpi)*65536.).round().clamp(1.,u32::MAX as f64) as u32;
    let mut data=Vec::with_capacity(16);
    for _ in 0..2{
        data.extend_from_slice(&dpi.to_be_bytes());
        data.extend_from_slice(&[0,1,0,1]);
    }
    w.resource(1005,&data)?;
    if let Some(index)=layers.iter().position(|p|p.layer.is_some_and(|l|l.id==doc.active)){
        w.resource(1024,&(index as u16).to_be_bytes())?;
        let mut selection=vec![0,1];
        selection.extend_from_slice(&layers[index].id.to_be_bytes());
        w.resource(1069,&selection)?;
    }
    if let Some(icc)=doc.assets.get(ICC_KEY){
        if icc.len()>8<<20{return Err("嵌入颜色配置超过 8 MiB".into());}
        if !icc.is_empty(){w.resource(1039,icc)?;}
    }
    if !extras.is_empty(){
        let mut names=vec![];
        let mut fallback=vec![];
        for (title,_) in extras{
            binary::unicode(title,&mut names)?;
            if names.len()>65536{return Err("附加通道名称过长".into());}
            let name:Vec<_>=title.chars().take(255).map(|c|if c.is_ascii(){c as u8}else{b'_'}).collect();
            fallback.push(name.len() as u8);
            fallback.extend(name);
        }
        w.resource(1006,&fallback)?;
        w.resource(1045,&names)?;
    }
    for (name,data) in &doc.assets{
        if let Some(id)=name.strip_prefix("psd.resource.").and_then(|s|s.parse::<u16>().ok())&&extra::resource(id){
            w.resource(id,data)?;
        }
    }
    Ok(())
}
fn layer_mask<W:Write+Seek>(w:&mut Output<W>,l:&Layer,mask:Bounds)->Res<()>{
    let feather=l.metadata.get("psd.feather").and_then(|s|s.parse::<f64>().ok()).filter(|v|v.is_finite()&&*v>0.);
    let density=l.mask_density!=ONE;
    let mut flags=u8::from(l.mask_linked)|u8::from(!l.mask_enabled)<<1;
    if density||feather.is_some(){flags|=16;}
    w.u32(if feather.is_some(){28}else{20})?;
    w.bounds(mask)?;
    w.u8(if l.mask_default>=32768{255}else{0})?;
    w.u8(flags)?;
    if flags&16!=0{
        w.u8(u8::from(density)|u8::from(feather.is_some())<<1)?;
        if density{w.u8(byte(l.mask_density))?;}
        if let Some(v)=feather{w.put(&v.to_be_bytes())?;}
        if !density{w.u8(0)?;}
    }else{w.u16(0)?;}
    Ok(())
}
fn record<W:Write+Seek>(w:&mut Output<W>,doc:&Document,h:Header,p:&mut Part<'_>)->Res<()>{
    let l=p.layer;
    let name=l.map_or(if p.paper.is_some(){"纸张"}else{"</Layer group>"},|l|l.name.as_str());
    let mode=l.map_or(*b"norm",|l|if l.group&&l.passthrough&&l.blend==Blend::Normal{*b"pass"}else{KEYS[l.blend as usize]});
    w.bounds(p.rect)?;
    w.u16(p.channels.len() as u16)?;
    for ch in &mut p.channels{
        w.u16(ch.id as u16)?;
        ch.pos=w.pos()?;
        w.size(0,h.long())?;
    }
    w.put(b"8BIM")?;
    w.put(if mode==*b"pass"{b"norm"}else{&mode})?;
    w.u8(l.map_or(255,|l|byte(l.opacity)))?;
    w.u8(u8::from(l.is_some_and(|l|l.clip)))?;
    let mut flags=8u8;
    if p.section!=0{flags|=16;}
    if l.is_some_and(|l|!l.visible){flags|=2;}
    if l.is_some_and(|l|l.alpha_lock){flags|=1;}
    w.u8(flags)?;
    w.u8(0)?;
    w.section(false,1,|w|{
        if let (Some(layer),Some(mask))=(l,p.mask){layer_mask(w,layer,mask)?;}else{w.u32(0)?;}
        w.u32(0)?;
        w.pascal(name,4)?;
        let mut text=vec![];
        binary::unicode(name,&mut text)?;
        w.tag(b"luni",&text,h.long(),2)?;
        w.tag(b"lyid",&p.id.to_be_bytes(),h.long(),2)?;
        if p.section!=0{
            let mut data=p.section.to_be_bytes().to_vec();
            if p.section!=3{data.extend_from_slice(b"8BIM");data.extend_from_slice(&mode);}
            w.tag(b"lsct",&data,h.long(),2)?;
        }
        if let Some(color)=p.paper{
            let mut data=b"PAP1".to_vec();
            for c in color{data.extend_from_slice(&c.to_be_bytes());}
            w.tag(b"mDpp",&data,h.long(),2)?;
        }
        if let Some(l)=l{
            let locked=u32::from(l.alpha_lock)|(u32::from(l.lock_pixels)<<1)
                |(u32::from(l.lock_position)<<2)|(u32::from(l.locked)<<31);
            if locked!=0{w.tag(b"lspf",&locked.to_be_bytes(),h.long(),2)?;}
            if l.fill_opacity!=ONE{w.tag(b"iOpa",&[byte(l.fill_opacity),0,0,0],h.long(),2)?;}
            if l.tag!=0{w.tag(b"lclr",&[0,l.tag,0,0,0,0,0,0],h.long(),2)?;}
            for label in &p.tags{
                let k=extra::tag(label).filter(extra::editable).ok_or(BAD)?;
                let value=doc.assets.get(label).ok_or("PSD 原生对象记录不完整")?;
                w.tag(&k,value,h.long(),2)?;
            }
        }
        Ok(())
    })
}

fn layer_data<W:Write+Seek>(w:&mut Output<W>,parts:&mut [Part<'_>],h:Header,b:&mut Budget<'_>)->Res<()>{
    for p in parts{
        let l=p.layer;
        for ch in &p.channels{
            let start=w.pos()?;
            let id=ch.id;
            let target=if id==-2{p.mask.ok_or(BAD)?}else{p.rect};
            let channel=if id<0{3}else{id as usize};
            let stride=h.stride();
            let blank=if id==-2{l.map_or(0,|l|l.mask_default)}else{0};
            let plane=l.map(|l|l.plane(id==-2));
            channels::encode(w,h,target,b,|y,line|{
                if let Some(color)=p.paper{
                    let v=color[channel];
                    if stride==1{line.fill(byte(v));}
                    else{for pair in line.chunks_exact_mut(2){pair.copy_from_slice(&v.to_be_bytes());}}
                    return Ok(());
                }
                line.fill(0);
                if let Some(margin)=ch.extra{margin.write(target,y,line,stride);}
                if y<0||y>=h.height as i32{return Ok(());}
                let y=y as u32;
                let Some(plane)=plane else{return Ok(());};
                let mut x=target.x.max(0) as u32;
                let end=(target.right().max(0) as u32).min(h.width);
                while x<end{
                    let i=(i64::from(x)-i64::from(target.x)) as usize;
                    let n=tiles::span(x,end);
                    if let Some(page)=plane.tile(tiles::coord(x,y)){
                        let first=tiles::offset(x,y);
                        for (j,pixel) in page.pixels()[first..first+n].iter().enumerate(){
                            channels::put(line,i+j,stride,pixel[channel]);
                        }
                    }else if blank!=0{
                        for j in 0..n{channels::put(line,i+j,stride,blank);}
                    }
                    x+=n as u32;
                }
                Ok(())
            })?;
            let n=w.pos()?-start;
            w.patch(ch.pos,n,h.long())?;
        }
    }
    Ok(())
}
fn directory<W:Write+Seek>(w:&mut Output<W>,doc:&Document,parts:&mut [Part<'_>],h:Header,b:&mut Budget<'_>)->Res<()>{
    w.section(h.long(),1,|w|{
        let deep=h.depth==Depth::Sixteen;
        if deep{
            w.size(0,h.long())?;
            w.u32(0)?;
            w.put(b"8BIMLr16")?;
        }
        w.section(h.long(),if deep{4}else{1},|w|{
            let start=w.pos()?;
            // Negative count distinguishes merged transparency from named alpha.
            w.u16((-(parts.len() as i16)) as u16)?;
            for part in parts.iter_mut(){record(w,doc,h,part)?;}
            layer_data(w,parts,h,b)?;
            let consumed=w.pos()?-start;
            w.pad(consumed,2)
        })?;
        if !deep{w.u32(0)?;}
        w.tag(if deep{b"Mt16"}else{b"Mtrn"},&[],h.long(),4)?;
        for label in extra::keys(doc.metadata.get(extra::TAGS)){
            let tag=extra::tag(&label).filter(extra::global).ok_or(BAD)?;
            w.tag(&tag,doc.assets.get(&label).ok_or(BAD)?,h.long(),4)?;
        }
        Ok(())
    })
}
fn merged<W:Write+Seek>(w:&mut Output<W>,doc:&Document,h:Header,extras:&[(String,&Tiles)],b:&mut Budget<'_>)->Res<()>{
    let width=h.width as usize;
    let nrows=h.height as usize*h.channels;
    let stride=h.stride();
    let entry=if h.long(){4}else{2};
    let memory=nrows*entry;
    b.claim(memory+width*(stride*4+8))?;
    w.u16(1)?;
    let table=w.pos()?;
    let mut lengths=vec![0u8;memory];
    w.put(&lengths)?;
    let mut line=vec![0;width*stride];
    let mut packed=Vec::with_capacity(width*stride*2);
    let area=u64::from(h.width)*u64::from(h.height);
    b.charge(area*h.channels as u64*stride as u64)?;
    // Reuse the composite across planes when cheap. For a large PSB a
    // single row suffices even when the image contains hundreds of layers.
    let reuse=area*8<=b.free.min(64<<20) as u64;
    let mut pixels=vec![[0u16;4];if reuse{area as usize}else{width}];
    for c in 0..h.channels{
        for y in 0..h.height{
            if y%8==0{b.ctx.checkpoint()?;}
            if c<4{
                let first=if reuse{y as usize*width}else{0};
                let span=&mut pixels[first..first+width];
                if c==0||!reuse{mousedraw_canvas::sample_span(doc,0,y,true,span);}
                for (i,p) in span.iter().enumerate(){
                    // The compatibility composite uses a white matte. Raw
                    // layers, masks and extra channels are never premultiplied.
                    let value=if c==3{p[3]}else{!mousedraw_canvas::mul(!p[c],p[3])};
                    channels::put(&mut line,i,stride,value);
                }
            }else{
                let mut x=0;
                while x<h.width{
                    let span=extras[c-4].1.row(x,y,h.width);
                    for (i,p) in span.iter().enumerate(){channels::put(&mut line,x as usize+i,stride,p[3]);}
                    x+=span.len() as u32;
                }
            }
            channels::pack(&line,&mut packed);
            let index=(c*h.height as usize+y as usize)*entry;
            if entry==2{
                let len=u16::try_from(packed.len()).map_err(|_|HUGE)?;
                lengths[index..index+2].copy_from_slice(&len.to_be_bytes());
            }else{lengths[index..index+4].copy_from_slice(&(packed.len() as u32).to_be_bytes());}
            w.put(&packed)?;
        }
    }
    let end=w.pos()?;
    w.goto(table)?;w.put(&lengths)?;w.goto(end)?;
    if !h.long()&&end>i32::MAX as u64{return Err(HUGE.into());}
    Ok(())
}

pub(super) fn save<W:Write+Seek>(output:W,doc:&Document,format:Format,budget:usize,ctx:&Context)->Res<Vec<String>>{
    doc.validate()?;
    let mut b=Budget::new(budget,ctx)?;
    if format==Format::Psd&&doc.width.max(doc.height)>30000{return Err(HUGE.into());}
    let extras=channels(doc)?;
    let h=Header{format,width:doc.width,height:doc.height,depth:doc.depth,channels:4+extras.len(),grayscale:false};
    let mut parts=plan(doc,h,&mut b)?;
    let mut w=Output::new(output)?;
    w.put(SIGNATURE)?;
    w.u16(if h.long(){2}else{1})?;
    w.put(&[0;6])?;
    w.u16(h.channels as u16)?;
    w.u32(h.height)?;
    w.u32(h.width)?;
    w.u16(if h.stride()==2{16}else{8})?;
    w.u16(3)?;
    w.u32(0)?;
    w.section(false,1,|w|resources(w,doc,&parts,&extras))?;
    directory(&mut w,doc,&mut parts,h,&mut b)?;
    merged(&mut w,doc,h,&extras,&mut b)?;
    ctx.checkpoint()?;
    w.inner.flush()?;
    Ok(b.warnings)
}
