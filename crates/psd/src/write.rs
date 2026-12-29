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
    real:Option<Bounds>,
    coverage:Option<(&'a Tiles,u16)>,
    pixels_outside:Option<margins::Rows<'a>>,
    mask_outside:Option<margins::Rows<'a>>,
    vector:Option<vector::Encoded>,
    shape:bool,
    object:Option<Vec<u8>>,
    text:Option<Vec<u8>>,
    placed:placed::Placement,
    adjustments:Vec<extra::Block>,
    style:styles::Row,
    settings:Option<Vec<u8>>,
    blank:u16,
    channels:Vec<Channel<'a>>,
    tags:Vec<String>,
}
impl Part<'_>{
    fn generated(&self)->bool{self.coverage.is_some()||self.vector.is_some()}
}
fn user_bounds(t:&Tiles,base:u16,h:Header)->Res<Bounds>{
    if !matches!(base,0|ONE){return Ok(h.rectangle());}
    let r=bounds(t,h)?;
    Ok(if r.empty(){Bounds{x:0,y:0,w:1,h:1}}else{r})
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
fn plan<'a>(doc:&'a Document,h:Header,b:&mut Budget<'_>,catalog:&mut Option<comps::Encoded>,embedded:&mut placed::Export,styles:&mut styles::Plan)->Res<Vec<Part<'a>>>{
    let mut layout=Vec::with_capacity(1+doc.layers.len()*2);
    if doc.paper.is_some(){layout.push(None);}
    order(doc,None,&mut layout);
    let mut ids=doc.layers.iter().filter_map(|l|u32::try_from(l.id).ok()).collect::<BTreeSet<_>>();
    let mut next=1u32;
    let mut text_index=0i32;
    let mut out=vec![];
    for (i,layer) in layout.into_iter().enumerate(){
        b.ctx.checkpoint()?;
        let paper=if i==0{doc.paper}else{None};
        let mut p=Part{layer,section:0,paper,id:0,rect:Bounds::default(),mask:None,real:None,
            coverage:None,pixels_outside:None,mask_outside:None,vector:None,shape:false,object:None,text:None,placed:placed::Placement::default(),
            adjustments:vec![],style:styles::Row::default(),settings:None,blank:0,channels:vec![],tags:vec![]};
        if let Some(l)=layer{
            if l.group{p.section=if l.expanded{1}else{2};}else{p.rect=bounds(&l.pixels,h)?;}
            p.coverage=mousedraw_canvas::vector_mask::for_layer(doc,l);
            if !l.group{
                p.pixels_outside=margins::Rows::load(doc,l,false,b)?;
                if let Some(rows)=&p.pixels_outside{p.rect=p.rect.union(rows.rect)?;}
            }
            p.vector=vector::plan(doc,l,b)?;
            p.blank=l.mask_default;
            if let Some(t)=&l.mask{
                let mut r=user_bounds(t,l.mask_default,h)?;
                p.mask_outside=margins::Rows::load(doc,l,true,b)?;
                if let Some(rows)=&p.mask_outside{r=r.union(rows.rect)?;}
                if p.vector.is_some(){p.real=Some(r);}
                p.mask=Some(r);
            }
            if p.generated(){
                let user=if l.mask.is_some()&&l.mask_enabled{l.mask_strength(l.mask_default)}else{ONE};
                p.blank=mousedraw_canvas::mul(user,p.coverage.map_or(ONE,|(_,base)|base));
                let mut r=p.mask.unwrap_or_default();
                if let Some((cache,_))=p.coverage{r=r.union(bounds(cache,h)?)?;}
                if !matches!(p.blank,0|ONE){r=h.rectangle();}
                if r.empty(){r=Bounds{x:0,y:0,w:1,h:1};}
                p.mask=Some(r);
            }
            match object::encode(l,doc.dimensions(),doc.depth,b.free,b.ctx){
                Ok(Some(data))=>{b.claim(data.len())?;p.object=Some(data);}
                Ok(None)=>{}
                Err(_)=>{b.ctx.checkpoint()?;b.warn(object::UNSUPPORTED);}
            }
            if let Ok(id)=u32::try_from(l.id){p.id=id;}
            p.tags=extra::reusable(doc,l,b)?;
            p.placed=embedded.layer(doc,l,&mut p.tags,b)?;
            p.adjustments=adjust::plan(l,&mut p.tags,b)?;
            p.style=styles.layer(doc,l,&mut p.tags,b)?;
            let has_paths=p.object.is_some()&&!mousedraw_typography::is_text(l)
                &&l.metadata.get(mousedraw_paths::ROW).is_some_and(|s|s.contains("\"vector\""));
            if p.generated()||has_paths{p.tags.retain(|s|!extra::tag(s).as_ref().is_some_and(vector::shape::owns));}
            if has_paths{
                if !p.generated()&&p.placed.native.is_none()&&p.adjustments.is_empty()
                    &&let Some(exact)=&mut p.object
                    &&let Some(blocks)=vector::shape::plan(l,doc.dimensions(),exact,b.free){
                    b.claim(36+blocks.iter().map(|(_,raw)|raw.len()).sum::<usize>())?;
                    p.style.blocks.extend(blocks);
                    p.shape=true;
                }else{b.warn(vector::shape::PARTIAL);}
            }else{
                p.shape=p.tags.iter().any(|s|extra::tag(s)==Some(*b"vsms"));
            }
            let original=p.tags.iter().find(|s|extra::tag(s)==Some(*b"TySh"))
                .and_then(|s|doc.assets.get(s)).map(|s|s.as_ref());
            if original.is_none()&&mousedraw_typography::is_text(l){
                if let Some(data)=type_layer::encode(l,text_index,b.free){
                    b.claim(data.len())?;
                    p.text=Some(data);
                }else{b.warn(type_layer::PIXELS);}
            }
            if let Some(native)=original.or(p.text.as_deref()){
                text_index+=1;
                if let Some(data)=p.object.take(){
                    p.object=type_layer::wrap(native,&data);
                    if p.object.is_none(){b.warn(object::UNSUPPORTED);}else{b.claim(36)?;}
                }
            }
            if l.metadata.contains_key("mds1.row")&&let Some(info)=l.metadata.get("mds1.row")
                &&["\"adjustment\"","\"smart\"","\"text\"","\"style\"","\"vector\""].iter().any(|k|info.contains(k))
                &&p.object.is_none()&&p.vector.is_none()&&p.placed.native.is_none()&&p.placed.exact.is_none()&&p.adjustments.is_empty()&&p.style.blocks.is_empty(){
                b.warn("部分旧工程对象仅按已有像素写出，编辑参数请保留在 MDS 正本中");
            }
        }else if paper.is_some(){p.rect=h.rectangle();}
        else{p.section=3;}
        if p.id==0{
            while !ids.insert(next){next+=1;}
            p.id=next;next+=1;
        }
        if let Some(l)=layer&&(catalog.is_some()||doc.metadata.contains_key("psd.comps.decoded")){
            let data=if let Some(c)=catalog.as_mut(){c.layer(l,p.id,styles,b)?}else{None};
            p.settings=comps::merge(doc,&mut p.tags,data.as_deref(),b)?;
        }
        for id in [-1,0,1,2,-2,-3]{
            if id==-2&&p.mask.is_none()||id==-3&&p.real.is_none(){continue;}
            let extra=if let Some(l)=layer&&(!l.group||id<=-2)&&!(id==-2&&p.generated()){
                Border::load(doc,l,if id==-3{-2}else{id},b)?
            }else{None};
            if let Some(border)=&extra{
                if id==-3{p.real=Some(p.real.ok_or(BAD)?.union(border.rect)?);}
                else if id==-2{p.mask=Some(p.mask.ok_or(BAD)?.union(border.rect)?);}
                else{p.rect=p.rect.union(border.rect)?;}
            }
            p.channels.push(Channel{id,pos:0,extra});
        }
        out.push(p);
    }
    Ok(out)
}
fn resources<W:Write+Seek>(w:&mut Output<W>,doc:&Document,layers:&[Part<'_>],extras:&[(String,&Tiles)],catalog:Option<&comps::Encoded>,styles:&styles::Plan,paths:&vector::catalog::Directory)->Res<()>{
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
    if let Some(c)=catalog{w.resource(1065,&c.resource)?;}
    styles.resources(w)?;
    paths.resources(w)?;
    for (name,data) in &doc.assets{
        if let Some(id)=name.strip_prefix("psd.resource.").and_then(|s|s.parse::<u16>().ok())&&extra::resource(id){
            if matches!(id,1037|1049)&&styles.light.is_some(){continue;}
            if paths.replaces(id){continue;}
            if id==1065&&(catalog.is_some()||doc.metadata.contains_key("psd.comps.decoded")){continue;}
            w.resource(id,data)?;
        }
    }
    Ok(())
}
fn layer_mask<W:Write+Seek>(w:&mut Output<W>,l:&Layer,mask:Bounds,p:&Part<'_>)->Res<()>{
    let user=l.mask.is_some()&&(!p.generated()||p.real.is_some());
    let feather=l.metadata.get("psd.feather").and_then(|s|s.parse::<f64>().ok()).filter(|v|user&&v.is_finite()&&*v>0.);
    let density=user&&l.mask_density!=ONE;
    let vector_density=p.vector.as_ref().map_or(255,|v|v.density);
    let vector_feather=p.vector.as_ref().map_or(0.,|v|v.feather);
    let user_flags=u8::from(l.mask_linked)|u8::from(!l.mask_enabled)<<1;
    let mut flags=if p.generated(){8}else{user_flags};
    let params=u8::from(density)|u8::from(feather.is_some())<<1
        |u8::from(vector_density!=255)<<2|u8::from(vector_feather!=0.)<<3;
    if params!=0{flags|=16;}
    let mut data=Vec::with_capacity(60);
    for value in mask.edges(){data.extend_from_slice(&value.to_be_bytes());}
    data.push(if p.blank>=32768{255}else{0});
    data.push(flags);
    if let Some(real)=p.real{
        data.push(user_flags|16);
        data.push(if l.mask_default>=32768{255}else{0});
        for value in real.edges(){data.extend_from_slice(&value.to_be_bytes());}
    }
    if params!=0{
        data.push(params);
        if density{data.push(byte(l.mask_density));}
        if let Some(v)=feather{data.extend_from_slice(&v.to_be_bytes());}
        if vector_density!=255{data.push(vector_density);}
        if vector_feather!=0.{data.extend_from_slice(&vector_feather.to_be_bytes());}
    }
    data.resize(data.len().next_multiple_of(4),0);
    w.u32(data.len() as u32)?;
    w.put(&data)?;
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
    if p.section!=0||p.shape{flags|=16;}
    if l.is_some_and(|l|!l.visible){flags|=2;}
    if l.is_some_and(|l|l.alpha_lock){flags|=1;}
    w.u8(flags)?;
    w.u8(0)?;
    w.section(false,1,|w|{
        if let (Some(layer),Some(mask))=(l,p.mask){layer_mask(w,layer,mask,p)?;}else{w.u32(0)?;}
        w.u32(p.style.ranges.len()as u32)?;
        w.put(&p.style.ranges)?;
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
            if let Some(v)=&p.vector{
                w.tag(b"vmsk",&v.native,h.long(),2)?;
                if let Some(exact)=&v.exact{w.tag(b"mDvm",exact,h.long(),2)?;}
            }
            if let Some(data)=&p.object{w.tag(b"mDob",data,h.long(),2)?;}
            if let Some(data)=&p.text{w.tag(b"TySh",data,h.long(),2)?;}
            if let Some(data)=&p.placed.native{w.tag(b"SoLd",data,h.long(),2)?;}
            if let Some(data)=&p.placed.exact{w.tag(b"mDfx",data,h.long(),2)?;}
            for (k,data) in &p.adjustments{w.tag(k,data,h.long(),2)?;}
            for (k,data) in &p.style.blocks{w.tag(k,data,h.long(),2)?;}
            if let Some(data)=&p.settings{w.tag(b"shmd",data,h.long(),2)?;}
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
            let target=match id{-2=>p.mask.ok_or(BAD)?,-3=>p.real.ok_or(BAD)?,_=>p.rect};
            let channel=if id<0{3}else{id as usize};
            let stride=h.stride();
            let blank=if id<=-2{l.map_or(0,|l|l.mask_default)}else{0};
            let plane=l.map(|l|l.plane(id<=-2));
            let combined=id==-2&&p.generated();
            channels::encode(w,h,target,b,|y,line|{
                if let Some(color)=p.paper{
                    let v=color[channel];
                    if stride==1{line.fill(byte(v));}
                    else{for pair in line.chunks_exact_mut(2){pair.copy_from_slice(&v.to_be_bytes());}}
                    return Ok(());
                }
                if blank==0||combined{line.fill(0);}
                else if stride==1{line.fill(byte(blank));}
                else{for v in line.chunks_exact_mut(2){v.copy_from_slice(&blank.to_be_bytes());}}
                if let Some(margin)=ch.extra{margin.write(target,y,line,stride);}
                let outside=if id<=-2{p.mask_outside.as_ref()}else{p.pixels_outside.as_ref()};
                if let Some(rows)=outside&&!combined{rows.write(target,y,channel,line,stride);}
                if y<0||y>=h.height as i32{return Ok(());}
                let y=y as u32;
                let Some(plane)=plane else{return Ok(());};
                let mut x=target.x.max(0) as u32;
                let end=(target.right().max(0) as u32).min(h.width);
                while x<end{
                    let i=(i64::from(x)-i64::from(target.x)) as usize;
                    let n=tiles::span(x,end);
                    if combined{
                        let layer=l.ok_or(BAD)?;
                        let key=tiles::coord(x,y);
                        let first=tiles::offset(x,y);
                        let raster=layer.mask.as_ref().filter(|_|layer.mask_enabled);
                        let user=raster.and_then(|t|t.tile(key));
                        let cache=p.coverage.and_then(|(t,_)|t.tile(key));
                        let base=p.coverage.map_or(ONE,|(_,a)|a);
                        for j in 0..n{
                            let raw=user.map_or(blank,|t|t.pixels()[first+j][3]);
                            let a=if raster.is_some(){layer.mask_strength(raw)}else{ONE};
                            let v=cache.map_or(base,|t|t.pixels()[first+j][3]);
                            channels::put(line,i+j,stride,mousedraw_canvas::mul(a,v));
                        }
                    }else if let Some(page)=plane.tile(tiles::coord(x,y)){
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
fn directory<W:Write+Seek>(w:&mut Output<W>,doc:&Document,parts:&mut [Part<'_>],h:Header,b:&mut Budget<'_>,embedded:&placed::Export,styles:&styles::Plan,paths:&vector::catalog::Directory)->Res<()>{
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
        embedded.write(w,h,b)?;
        styles.patterns(w,doc,b)?;
        paths.tags(w,h)?;
        let original_links=parts.iter().flat_map(|p|&p.tags).any(|k|
            matches!(extra::tag(k).as_ref(),Some(b"SoLd"|b"PlLd"|b"plLd"|b"SoLE")));
        for label in extra::keys(doc.metadata.get(extra::TAGS)){
            let tag=extra::tag(&label).filter(extra::global).ok_or(BAD)?;
            if tag==*b"Patt"&&!styles.pool.data.is_empty(){continue;}
            if matches!(&tag,b"lnkD"|b"lnk2"|b"lnk3")&&!original_links{continue;}
            if tag==*b"Txt2"&&parts.iter().any(|p|p.text.is_some()){continue;}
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
    save_at(output,doc,format,budget,ctx,0)
}
pub(super) fn save_at<W:Write+Seek>(output:W,doc:&Document,format:Format,budget:usize,ctx:&Context,depth:u8)->Res<Vec<String>>{
    doc.validate()?;
    let mut b=Budget::new(budget,ctx)?;
    if format==Format::Psd&&doc.width.max(doc.height)>30000{return Err(HUGE.into());}
    let extras=channels(doc)?;
    let h=Header{format,width:doc.width,height:doc.height,depth:doc.depth,channels:4+extras.len(),grayscale:false};
    let mut catalog=comps::Encoded::plan(doc,&mut b)?;
    let mut embedded=placed::Export::new(doc,depth);
    let mut styles=styles::Plan::default();
    let mut parts=plan(doc,h,&mut b,&mut catalog,&mut embedded,&mut styles)?;
    let paths=vector::catalog::Directory::plan(doc,&mut b)?;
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
    w.section(false,1,|w|resources(w,doc,&parts,&extras,catalog.as_ref(),&styles,&paths))?;
    directory(&mut w,doc,&mut parts,h,&mut b,&embedded,&styles,&paths)?;
    merged(&mut w,doc,h,&extras,&mut b)?;
    ctx.checkpoint()?;
    w.inner.flush()?;
    Ok(b.warnings)
}
