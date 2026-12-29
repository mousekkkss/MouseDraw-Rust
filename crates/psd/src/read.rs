use super::*;
use channels::Plane;
use serde_json::json;
use std::collections::BTreeSet;

pub(super) fn header<R:Read+Seek>(r:&mut Input<R>)->Res<Header>{
    if &r.array::<4>()?!=SIGNATURE{return Err("不是 Photoshop 文件".into());}
    let format=match r.u16()?{
        1=>Format::Psd,
        2=>Format::Psb,
        _=>return Err("不支持该 Photoshop 文件版本".into()),
    };
    if r.array::<6>()?!=[0;6]{return Err(BAD.into());}
    let channels=r.u16()? as usize;
    let (height,width)=(r.u32()?,r.u32()?);
    let max=if format==Format::Psd{30000}else{mousedraw_canvas::MAX_SIDE};
    if !(1..=max).contains(&width)||!(1..=max).contains(&height){
        return Err("PSD 或 PSB 尺寸超出画布范围".into());
    }
    let depth=match r.u16()?{8=>Depth::Eight,16=>Depth::Sixteen,
        _=>return Err("请先转换为 8 位或 16 位 PSD 文件".into())};
    let grayscale=match r.u16()?{1=>true,3=>false,
        _=>return Err("请先将 Photoshop 文件转为 RGB 或灰度模式".into())};
    let info=Header{format,width,height,channels,depth,grayscale};
    if !(info.colors()..=56).contains(&channels){return Err(BAD.into());}
    Ok(info)
}
#[derive(Default)]
struct Info{
    paths:vector::catalog::Directory,
    layout:layout::Source,
    active:Option<usize>,
    selected:Option<u32>,
    names:Vec<String>,
    alpha:bool,
    matte:bool,
}
fn resources<R:Read+Seek>(r:&mut Input<R>,d:&mut Document,s:&mut Info,mode:Mode,b:&mut Budget<'_>)->Res<()>{
    let mut n=0;
    let mut unicode=false;
    while r.remaining()>=12{
        n+=1;
        if n>65536{return Err(BAD.into());}
        if n%64==0{b.ctx.checkpoint()?;}
        let sign=r.array::<4>()?;
        if !matches!(&sign,b"8BIM"|b"MeSa"|b"PHUT"|b"AgHg"|b"DCSR"){return Err(BAD.into());}
        let id=r.u16()?;
        let name=r.pascal_bytes(2)?;
        let len=u64::from(r.u32()?);
        r.section(len,2,|r|{
            match id{
                1005 if len>=16=>{
                    let h=r.u32()? as f32/65536.;
                    let unit=r.u16()?;
                    if h>0.{d.dpi=if unit==2{h*2.54}else{h};}
                }
                1024 if len>=2=>s.active=Some(r.u16()? as usize),
                1069 if len>=6=>{
                    if r.u16()?>0{s.selected=Some(r.u32()?);}
                }
                1039 if (1..=(8<<20)).contains(&len)=>{
                    b.claim(len as usize+512)?;
                    d.assets.insert(ICC_KEY.into(),r.bytes(len as usize)?.into());
                }
                1039=>b.preserve("嵌入的颜色配置过大，未自动应用"),
                1006|1045 if id==1045||!unicode=>{
                    if len>65536{return Err(BAD.into());}
                    unicode=id==1045;
                    s.names.clear();
                    while r.remaining()>=if unicode{4}else{1}{
                        if s.names.len()>=56{return Err(BAD.into());}
                        s.names.push(if unicode{r.unicode()?}else{r.pascal(1)?});
                    }
                }
                _ if vector::catalog::resource(id)=>{
                    if mode==Mode::Layers{s.paths.collect(id,name,r,b)?;}
                }
                _ if extra::resource(id)&&len<=16<<20&&len*3<b.free as u64=>{
                    if matches!(id,1032|1050|1092|1097)&&d.assets.contains_key(&format!("psd.resource.{id}")){
                        b.preserve("文件中有多组同类参考线或切片，已读取第一组，其余请保留原件");
                        return Ok(());
                    }
                    b.claim(len as usize+512)?;
                    d.assets.insert(format!("psd.resource.{id}"),r.bytes(len as usize)?.into());
                }
                1032|1050|1092|1097=>b.preserve("参考线或切片数据超过预算，已跳过布局读取"),
                _=>{}
            }
            Ok(())
        })?;
    }
    Ok(())
}
struct Record{
    layer:Layer,
    rectangle:Bounds,
    mask:Option<Bounds>,
    real:Option<Bounds>,
    real_flags:Option<(u8,u16)>,
    generated:bool,
    vector:vector::Source,
    object:Option<Vec<u8>>,
    channels:Vec<(i16,u64)>,
    flags:u32,
    section:u32,
    blocks:Vec<extra::Block>,
    paper:Option<Color>,
}
impl Record{
    fn mask<R:Read+Seek>(&mut self,r:&mut Input<R>)->Res<()>{
        if r.remaining()==0{return Ok(());}
        self.mask=Some(r.bounds()?);
        self.layer.mask_default=word(r.u8()?);
        let flags=r.u8()?;
        self.generated=flags&8!=0;
        self.layer.mask_enabled=flags&2==0;
        self.layer.mask_linked=flags&1!=0;
        let separate=self.channels.iter().any(|&(id,_)|id==-3);
        if separate&&r.remaining()>=18{
            self.real_flags=Some((r.u8()?,word(r.u8()?)));
            self.real=Some(r.bounds()?);
        }
        if flags&16!=0&&r.remaining()>0{
            let params=r.u8()?;
            if params&1!=0{self.layer.mask_density=word(r.u8()?);}
            if params&2!=0{
                let value=f64::from_be_bytes(r.array()?);
                if value.is_finite()&&value>0.{
                    self.layer.metadata.insert("psd.feather".into(),value.to_string().into());
                }
            }
            if params&4!=0{self.vector.density=Some(r.u8()?);}
            if params&8!=0{self.vector.feather=f64::from_be_bytes(r.array()?);}
        }
        Ok(())
    }
    fn apply_blend(&mut self,key:[u8;4],b:&mut Budget<'_>){
        self.layer.passthrough=key==*b"pass";
        self.layer.blend=if self.layer.passthrough{Blend::Normal}
            else{blend(key).unwrap_or_else(||{b.preserve("无法识别的 PSD 混合模式按普通模式显示");Blend::Normal})};
    }
    fn tag<R:Read+Seek>(&mut self,r:&mut Input<R>,k:[u8;4],b:&mut Budget<'_>)->Res<()>{
        match &k{
            b"luni"=>self.layer.name=r.unicode()?,
            b"lyid"=>self.layer.id=u64::from(r.u32()?),
            b"lspf"=>self.flags=r.u32()?,
            b"lclr"=>self.layer.tag=r.u16()?.min(255) as u8,
            b"iOpa"=>self.layer.fill_opacity=word(r.u8()?),
            b"lsct"|b"lsdk"=>{
                self.section=r.u32()?;
                if self.section>3{return Err(BAD.into());}
                if r.remaining()>=8&&r.array::<4>()?==*b"8BIM"{
                    self.apply_blend(r.array()?,b);
                }
            }
            b"mDpp" if r.remaining()==12&&r.array::<4>()?==*b"PAP1"=>{
                self.paper=Some([r.u16()?,r.u16()?,r.u16()?,r.u16()?]);
            }
            b"vmsk"|b"vsms"|b"mDvm"|b"mDob"=>{
                let len=usize::try_from(r.remaining()).map_err(|_|LIMIT)?;
                let slot=match &k{
                    b"vmsk"|b"vsms"=>&mut self.vector.native,
                    b"mDvm"=>&mut self.vector.exact,
                    _=>&mut self.object,
                };
                if slot.is_some()||len>object::CAP||len+512>b.free/4{
                    b.preserve(if k==*b"mDob"{object::STALE}else{vector::FALLBACK});
                }else{
                    b.claim(len+512)?;
                    *slot=Some(r.bytes(len)?);
                }
            }
            k if extra::editable(k)=>{
                if k==b"tySh"{
                    b.preserve(extra::ADVANCED);
                }
                extra::keep(r,*k,&mut self.blocks,b)?;
            }
            _=>{}
        }
        Ok(())
    }
}
fn record<R:Read+Seek>(r:&mut Input<R>,head:Header,b:&mut Budget<'_>)->Res<Record>{
    let rectangle=r.bounds()?;
    let count=r.u16()?;
    if count>64{return Err(BAD.into());}
    let mut channels=vec![];
    for _ in 0..count{
        let id=r.u16()? as i16;
        let n=r.size(head.long())?;
        if channels.iter().any(|&(key,_)|key==id){return Err(BAD.into());}
        channels.push((id,n));
    }
    if r.array::<4>()?!=*b"8BIM"{return Err(BAD.into());}
    let mut rec=Record{layer:Layer::empty(0,""),rectangle,mask:None,real:None,channels,
        real_flags:None,generated:false,vector:vector::Source::default(),object:None,
        flags:0,section:0,blocks:vec![],paper:None};
    rec.apply_blend(r.array()?,b);
    rec.layer.opacity=word(r.u8()?);
    rec.layer.clip=r.u8()?!=0;
    let bits=r.u8()?;
    rec.layer.alpha_lock=bits&1!=0;
    rec.layer.visible=bits&2==0;
    r.skip(1)?;
    let length=u64::from(r.u32()?);
    r.section(length,1,|r|{
        let n=u64::from(r.u32()?);
        r.section(n,1,|r|rec.mask(r))?;
        let n=u64::from(r.u32()?);
        styles::read_ranges(r,n,&mut rec.layer,b)?;
        rec.layer.name=r.pascal(4)?;
        let mut count=0;
        while r.remaining()>=12{
            count+=1;
            if count>1024{return Err(BAD.into());}
            let (k,n)=r.tag(head.long())?;
            let pad=if matches!(&k,b"Txt2"|b"cinf"|b"extn"|b"CAI "|b"OCIO"){4}else{1};
            r.section(n,pad,|r|rec.tag(r,k,b))?;
            // Older writers may put a zero after an odd-sized payload
            // without counting it in the length. A signature starts with 8.
            if n%2!=0&&pad==1&&r.remaining()>0{
                let at=r.pos;
                if r.u8()?!=0{r.goto(at)?;}
            }
        }
        Ok(())
    })?;
    rec.layer.group=matches!(rec.section,1|2);
    rec.layer.expanded=rec.section!=2;
    if !rec.layer.group{rec.layer.passthrough=false;}
    if rec.layer.name.is_empty(){rec.layer.name=if rec.layer.group{"图层组"}else{"图层"}.into();}
    rec.layer.alpha_lock|=rec.flags&1!=0;
    rec.layer.lock_pixels=rec.flags&2!=0;
    rec.layer.lock_position=rec.flags&4!=0;
    rec.layer.locked=rec.flags&0x8000_0000!=0;
    if rec.layer.metadata.contains_key("psd.feather"){b.preserve("蒙版羽化参数已保留，预览请对照原图");}
    Ok(rec)
}

fn layer_pixels<R:Read+Seek>(
    r:&mut Input<R>,rec:&mut Record,head:Header,doc:&mut Document,b:&mut Budget<'_>,
)->Res<()>{
    let l=&mut rec.layer;
    let shape=rec.section==0&&rec.vector.native.is_some()&&vector::shape::present(&rec.blocks);
    let vector=shape||rec.section!=3&&rec.vector.apply(doc,l,b)?;
    let synthesized=rec.generated||rec.real.is_some();
    let real=rec.channels.iter().any(|&(id,n)|id==-3&&n>=2)
        &&(vector||!rec.channels.iter().any(|&(id,n)|id==-2&&n>=2));
    if real&&let Some((flags,base))=rec.real_flags{
        l.mask_default=base;
        l.mask_linked=flags&1!=0;
        l.mask_enabled=flags&2==0;
    }else if synthesized{
        // The generated compatibility channel has both densities baked in.
        l.mask_density=ONE;
        l.metadata.remove("psd.feather");
    }
    let skip_composite=real||vector&&synthesized;
    let mut has_color=false;
    let mut has_alpha=false;
    let mut seen_mask=false;
    for &(id,n) in &rec.channels{
        if n==0{continue;}
        if id==-2&&skip_composite||id==-3&&!real{r.skip(n)?;continue;}
        let use_real=id==-3;
        let mask=id==-2||use_real;
        let rect=if use_real{rec.real.or(rec.mask)}else if mask{rec.mask}else{Some(rec.rectangle)};
        let Some(rect)=rect else{
            if n<=2{r.skip(n)?;continue;}
            return Err(BAD.into());
        };
        let channel=match id{
            -2|-1|-3=>3,
            0..=2 if (id as usize)<head.colors()=>id as usize,
            _=>{r.skip(n)?;continue;}
        };
        if rec.section==3||l.group&&!mask{
            r.skip(n)?;continue;
        }
        if mask{
            if seen_mask{return Err(BAD.into());}
            seen_mask=true;
        }else if id==-1{has_alpha=true;}else{has_color=true;}
        let (pixels,blank)=if mask{(l.mask.get_or_insert_default(),l.mask_default)}else{(&mut l.pixels,0)};
        let mut plane=Plane{pixels,channel,blank,rect,head};
        let mut margin=extra::Overflow::new(rect,head,b)?;
        r.section(n,1,|r|{
            channels::plane(r,head,rect,margin.is_none().then_some(blank),b,|_,y,line,b|{
                if let Some(extra)=margin.as_mut(){extra.row(y,line);}
                plane.apply(y,Some(line),b)
            })
        })?;
        if let Some(m)=margin{m.store(doc,l,if mask{-2}else{id});}
    }
    if has_color&&!has_alpha&&!rec.rectangle.empty(){
        let mut a=Plane{pixels:&mut l.pixels,channel:3,blank:0,rect:rec.rectangle,head};
        let mut margin=extra::Overflow::new(rec.rectangle,head,b)?;
        let row=margin.as_ref().map(|_|vec![255;rec.rectangle.w as usize*head.stride()]);
        for y in 0..rec.rectangle.h{
            if y%32==0{b.ctx.checkpoint()?;}
            a.apply(y,None,b)?;
            if let (Some(m),Some(line))=(&mut margin,&row){m.row(y,line);}
        }
        if let Some(m)=margin{m.store(doc,l,-1);}
    }
    if !skip_composite&&l.mask.is_none()&&rec.mask.is_some_and(Bounds::empty){l.mask=Some(Tiles::default());}
    margins::import(doc,l,head.grayscale,b)?;
    if shape{
        let data=rec.object.take();
        vector::shape::restore(doc,l,&mut rec.vector,&mut rec.blocks,data.as_deref(),!has_color||rec.rectangle.empty(),b)?;
        if let Some(data)=data{b.free+=data.len()+512;}
    }
    let native=rec.blocks.iter().find(|(k,_)|k==b"TySh").map(|(_,data)|data.as_slice());
    if let Some(data)=rec.object.take(){
        let restored=type_layer::unwrap(native,&data).ok_or_else(||object::STALE.to_owned())
            .and_then(|payload|object::restore(l,doc.dimensions(),doc.depth,payload,b.free,b.ctx));
        match restored{
            Ok(n)=>b.claim(n)?,
            Err(_)=>{b.ctx.checkpoint()?;b.preserve(object::STALE);}
        }
        b.free+=data.len()+512;
    }
    if let Some(raw)=native&&!mousedraw_typography::is_text(l){
        if !l.group&&let Some(t)=type_layer::decode(raw,b.free)
            &&let Ok(value)=serde_json::to_string(&t)&&value.len()<=object::CAP&&value.len()+256<b.free/2{
            b.claim(value.len()+256)?;
            l.metadata.insert(mousedraw_typography::TEXT.into(),value.into());
            b.preserve(type_layer::EDITABLE);
        }else{b.preserve(extra::ADVANCED);}
    }
    if let Some(raw)=rec.vector.native.take(){b.free+=raw.len()+512;}
    if let Some(raw)=rec.vector.exact.take(){b.free+=raw.len()+512;}
    adjust::restore(l,&mut rec.blocks,b)?;
    if (!has_color||rec.rectangle.empty())&&rec.blocks.iter().any(|(k,_)|matches!(k,b"GdFl"|b"PtFl"|b"SoCo")){
        l.metadata.insert("psd.fill.noPixels".into(),"true".into());
    }
    extra::bind(doc,l,std::mem::take(&mut rec.blocks),b.ctx)?;
    Ok(())
}
fn layered<R:Read+Seek>(r:&mut Input<R>,head:Header,doc:&mut Document,s:&mut Info,b:&mut Budget<'_>)->Res<()>{
    if r.remaining()<2{return Ok(());}
    let count=r.u16()? as i16;
    s.alpha|=count<0;
    let count=count.unsigned_abs() as usize;
    if count==0{return Ok(());}
    if count>2*mousedraw_canvas::MAX_LAYERS+1{return Err("PSD 图层数超出工程上限".into());}
    b.claim(count*2304)?;
    let mut records=Vec::with_capacity(count);
    let mut used=BTreeSet::new();
    let mut target=None;
    let mut next=1;
    for i in 0..count{
        b.ctx.checkpoint()?;
        let mut rec=record(r,head,b)?;
        b.claim(rec.layer.name.len())?;
        if rec.section!=3{
            let id=rec.layer.id;
            if id==0||!used.insert(id){
                while !used.insert(next){next+=1;}
                rec.layer.id=next;next+=1;
            }
            s.layout.layer(id,rec.layer.id);
            if s.active==Some(i)||target.is_none()&&s.selected.map(u64::from)==Some(id){
                target=Some(rec.layer.id);
            }
        }
        records.push(rec);
    }
    let mut parents=vec![];
    for rec in records.iter_mut().rev(){
        if rec.section==3{
            parents.pop().ok_or("PSD 图层组边界不完整")?;
        }else{
            rec.layer.parent=parents.last().copied();
            if rec.layer.group{
                if parents.len()>=64{return Err("PSD 图层组嵌套过深".into());}
                parents.push(rec.layer.id);
            }
        }
    }
    if !parents.is_empty(){return Err("PSD 图层组缺少结束标记".into());}
    for (i,mut rec) in records.into_iter().enumerate(){
        if i==0&&let Some(c)=rec.paper&&paper_matches(r,&rec,head,c,b)?{
            doc.paper=Some(c);
            continue;
        }
        layer_pixels(r,&mut rec,head,doc,b)?;
        if rec.section==3{continue;}
        doc.layers.push(rec.layer);
    }
    if let Some(last)=doc.layers.last(){
        doc.active=target.filter(|&id|doc.layer(id).is_some()).unwrap_or(last.id);
    }
    Ok(())
}
fn paper_matches<R:Read+Seek>(r:&mut Input<R>,rec:&Record,h:Header,c:Color,b:&mut Budget<'_>)->Res<bool>{
    let l=&rec.layer;
    if h.grayscale||rec.rectangle!=h.rectangle()||l.parent.is_some()||!l.visible||rec.mask.is_some()||l.group||l.clip
        ||rec.channels.len()!=4||rec.channels.iter().any(|&(id,n)|!(-1..=2).contains(&id)||n<2)
        ||rec.section!=0||rec.flags!=0||l.alpha_lock||l.tag!=0||!rec.blocks.is_empty()||rec.object.is_some()
        ||rec.vector.native.is_some()||rec.vector.exact.is_some()
        ||l.opacity!=ONE||l.fill_opacity!=ONE||l.blend!=Blend::Normal||!l.metadata.is_empty(){return Ok(false);}
    // A marker alone is not authoritative. Verify the file's real channels
    // before keeping the background implicit. If it was painted over by
    // another application, decode it again as an ordinary editable layer.
    let start=r.pos;
    for &(id,n) in &rec.channels{
        let value=c[if id<0{3}else{id as usize}];
        let mut equal=true;
        r.section(n,1,|r|{
            channels::plane(r,h,rec.rectangle,Some(value),b,|_,_,line,_|{
                if equal{
                    equal=if h.stride()==1{line.iter().all(|&v|v==byte(value))}
                        else{line.chunks_exact(2).all(|pair|pair==value.to_be_bytes())};
                }
                Ok(())
            })
        })?;
        if !equal{
            r.goto(start)?;
            return Ok(false);
        }
    }
    Ok(true)
}
fn directory<R:Read+Seek>(
    r:&mut Input<R>,head:Header,doc:&mut Document,mode:Mode,s:&mut Info,b:&mut Budget<'_>
)->Res<()>{
    let n=r.size(head.long())?;
    if n==0{return Ok(());}
    r.section(n,1,|r|{
        let size=r.size(head.long())?;
        let mut layers=(r.pos,size);
        r.section(size,1,|r|{if size>=2{s.alpha=(r.u16()? as i16)<0;}Ok(())})?;
        if r.remaining()>=4{
            let total=u64::from(r.u32()?);r.skip(total)?;
        }
        let mut count=0;
        let mut blocks=vec![];
        while r.remaining()>=12{
            count+=1;
            if count>4096{return Err(BAD.into());}
            let (key,n)=r.tag(head.long())?;
            r.section(n,4,|r|{
                match &key{
                    b"Lr16" if head.depth==Depth::Sixteen=>layers=(r.pos,n),
                    b"Layr" if head.depth==Depth::Eight&&size==0=>layers=(r.pos,n),
                    b"Mt16"|b"Mtrn"=>{s.alpha=true;s.matte=true;}
                    b"lnkE"=>b.preserve("链接内容仅使用内嵌预览，未访问外部文件"),
                    b"pths"|b"mDph" if mode==Mode::Layers=>s.paths.collect_tag(key,r,b)?,
                    b"mDgu"|b"mDsl" if mode==Mode::Layers=>s.layout.collect(key,r,b)?,
                    k if mode==Mode::Layers&&extra::global(k)=>extra::keep(r,*k,&mut blocks,b)?,
                    _=>{}
                }
                Ok(())
            })?;
        }
        if !blocks.is_empty(){
            let labels=extra::register(doc,0,blocks);
            doc.metadata.insert(extra::TAGS.into(),json!(labels).to_string().into());
        }
        if layers.1>=2{
            r.goto(layers.0)?;
            r.section(layers.1,1,|r|{
                if mode==Mode::Layers{layered(r,head,doc,s,b)}
                else{s.alpha|=(r.u16()? as i16)<0;Ok(())}
            })?;
        }
        Ok(())
    })
}

fn merged<R:Read+Seek>(
    r:&mut Input<R>,head:Header,doc:&mut Document,s:&Info,b:&mut Budget<'_>
)->Res<()>{
    let need=doc.layers.is_empty();
    let spare=head.channels-head.colors();
    let marked=s.names.first().is_some_and(|s|s.eq_ignore_ascii_case("transparency"))&&s.names.len()==spare;
    let has_alpha=spare>0&&(s.alpha||marked||s.names.len().max(spot::count(doc))<spare);
    let first=head.colors()+usize::from(has_alpha);
    let extra=head.channels-first;
    // When no extra channels are present the layer stream is authoritative.
    // Photoshop's compatibility image can be missing or deliberately blank.
    if !need&&extra==0{return Ok(());}
    if r.remaining()<2{return Err("未找到 PSD 兼容合成图或附加通道".into());}
    let mut flat=Layer::empty(1,"合成图");
    let mut planes=vec![Tiles::default();extra];
    let rect=head.rectangle();
    // A marked composite stores RGB pre-blended with white. Unmarked
    // composites and the actual layer data retain their hidden straight RGB.
    let white_matte=need&&has_alpha&&s.matte;
    let initial=if white_matte{[ONE,ONE,ONE,0]}else{[0;4]};
    channels::image(r,head,if need{0}else{first},white_matte,b,|index,y,line,b|{
        if index>=first{
            let mut p=Plane{pixels:&mut planes[index-first],channel:3,blank:0,rect,head};
            p.apply(y,Some(line),b)?;
        }else if need{
            let channel=if index<head.colors(){index}else{3};
            let mut p=Plane{pixels:&mut flat.pixels,channel,blank:initial[channel],rect,head};
            p.apply_with(y,Some(line),initial,b)?;
        }
        Ok(())
    })?;
    if need{
        if !has_alpha{
            let mut a=Plane{pixels:&mut flat.pixels,channel:3,blank:0,rect,head};
            for y in 0..head.height{if y%32==0{b.ctx.checkpoint()?;}a.apply(y,None,b)?;}
        }else if white_matte{
            // Process complete pages, including the padding outside the image.
            // Padding starts out transparent white and must become clear.
            let memory=flat.pixels.len()*size_of::<[u32;2]>();
            b.claim(memory)?;
            let mut keys=Vec::with_capacity(flat.pixels.len());
            keys.extend(flat.pixels.iter().map(|(key,_)|key));
            for key@[cx,cy] in keys{
                b.ctx.checkpoint()?;
                let (x0,y0)=(cx*tiles::EDGE,cy*tiles::EDGE);
                let mut used=false;
                for y in y0..y0+tiles::EDGE{
                    for p in flat.pixels.row_mut(x0,y,x0+tiles::EDGE){
                        let a=u32::from(p[3]);
                        if a==0{*p=[0;4];continue;}
                        used=true;
                        if a<65535{
                            for v in &mut p[..3]{
                                *v=((u32::from(*v).saturating_sub(65535-a)*65535+a/2)/a) as u16;
                                if head.stride()==1{*v=word(byte(*v));}
                            }
                        }
                    }
                }
                if !used{flat.pixels.set(key,None);b.free+=tiles::BYTES+512;}
            }
            b.free+=memory;
        }
        doc.layers.push(flat);
        doc.active=1;
        doc.paper=None;
    }
    if extra>0{
        let mut items=vec![];
        for (i,plane) in planes.into_iter().enumerate(){
            let key=format!("psd.channel.{i}");
            let name=s.names.get(i+usize::from(marked)).filter(|s|!s.is_empty()).cloned()
                .unwrap_or_else(||format!("Alpha {}",i+1));
            items.push(json!({"name":name,"plane":key}));
            doc.planes.insert(key,plane);
        }
        spot::annotate(doc,&mut items,b);
        spot::consume(doc);
        doc.metadata.insert(CHANNELS_KEY.into(),json!(items).to_string().into());
    }
    Ok(())
}
pub(super) fn open<R:Read+Seek>(source:R,mode:Mode,budget:usize,ctx:&Context,editable:bool)->Res<Imported>{
    let mut b=Budget::new(budget,ctx)?;
    let mut r=Input::new(source)?;
    let head=header(&mut r)?;
    let mut doc=Document::new(head.width,head.height,head.depth)?;
    doc.layers.clear();doc.dpi=72.;doc.paper=None;
    let mut info=Info::default();
    let n=u64::from(r.u32()?);r.skip(n)?;
    let n=u64::from(r.u32()?);
    r.section(n,1,|r|resources(r,&mut doc,&mut info,mode,&mut b))?;
    directory(&mut r,head,&mut doc,mode,&mut info,&mut b)?;
    if mode==Mode::Layers{std::mem::take(&mut info.paths).import(&mut doc,&mut b)?;}
    if mode==Mode::Layers&&!doc.layers.is_empty(){
        placed::restore(&mut doc,&mut b)?;
        let pool=styles::import(&mut doc,&mut b)?;
        comps::import(&mut doc,&pool,&mut b)?;
    }
    else{doc.assets.remove("psd.resource.1065");}
    if doc.layers.is_empty()&&mode==Mode::Layers{b.warn("PSD 中没有独立图层，已载入兼容合成图");}
    merged(&mut r,head,&mut doc,&info,&mut b)?;
    if mode==Mode::Layers{
        if std::mem::take(&mut info.layout).apply(&mut doc,&mut b).is_err(){
            ctx.checkpoint()?;
            b.preserve("参考线或切片无法解析，原生布局记录已保留");
        }
    }
    if editable&&let Err(error)=spot::upgrade(&mut doc,&mut b){
        ctx.checkpoint()?;
        b.warn(&format!("附加通道保留在原有目录中，未接入通道面板。{}",error.0));
    }
    if head.grayscale{b.warn("已将灰度通道扩展为 RGB");}
    if b.original&&mode==Mode::Layers{
        if r.limit<=128<<20&&r.limit*2<=b.free as u64{
            r.goto(0)?;
            let mut original=vec![0;r.limit as usize];
            for piece in original.chunks_mut(256<<10){ctx.checkpoint()?;r.exact(piece)?;}
            doc.assets.insert(ORIGINAL_KEY.into(),original.into());
            b.warn("已在工程附件中保留原始 Photoshop 文件");
        }else{b.warn("原件较大，未内嵌。请单独保留源文件");}
    }
    doc.validate()?;
    ctx.checkpoint()?;
    Ok(Imported{doc,warnings:b.warnings})
}
