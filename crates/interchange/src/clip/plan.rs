//! Translate only the selected canvas's hierarchy and the image/mask
//! references it actually reaches. A broken mask never reveals hidden paint.
use super::{blocks::Screen,sqlite::{Database,Row},*};
use mousedraw_canvas::{Blend,Color,MAX_LAYERS,LAYER_TAGS};
use std::collections::BTreeSet;

const TREE:&str="CLIP 的图层目录缺少记录、重复或存在循环";
const MISSING:&str="CLIP 有图层或蒙版缺少可用的完整像素缓存";
const CANVAS:&str="CLIP 的画布尺寸、单位或位深暂不支持";
const SPECIAL:&str="文字、矢量或特殊图层使用原文件的像素缓存，不能直接修改原对象参数。";
const EFFECTS:&str="部分图层效果、辅助线或专用绘制属性未转换，请与原件核对外观。";

fn note(notes:&mut Vec<String>,s:&str){
    if !notes.iter().any(|v|v==s){notes.push(s.to_owned());}
}

pub(super) struct Canvas{
    id:u64,
    pub(super) size:[u32;2],
    pub(super) dpi:f32,
    root:u64,
    current:u64,
    supported:bool,
}
impl Canvas{
    pub fn belongs(&self,row:&Row<'_>)->Result<bool>{
        Ok(!row.present("CanvasId")||row.index("CanvasId")?==self.id)
    }
    pub fn read(db:&mut Database<'_>,notes:&mut Vec<String>)->Result<Self>{
        let mut canvas=None;
        db.each("Canvas",512,2*MIB,|r|{
            if canvas.is_some(){note(notes,"文件有多张画布，只读取第一张。");return Ok(());}
            let dpi=r.number("CanvasResolution",72.).clamp(1.,10000.);
            let unit=r.index("CanvasUnit")?;
            let scale=if unit==2{dpi/25.4}else{1.};
            let size=["CanvasWidth","CanvasHeight"].map(|key|(r.number(key,0.)*scale).round() as u32);
            if size.iter().any(|v|*v==0||*v>1_000_000){return Err(CANVAS.into());}
            canvas=Some(Self{
                id:r.index("MainId")?,size,dpi:dpi as f32,root:r.index("CanvasRootFolder")?,
                current:r.index("CanvasCurrentLayer")?,
                supported:matches!(unit,0|2)&&r.number("CanvasChannelBytes",1.)==1.&&safe_size(size).is_ok(),
            });
            Ok(())
        })?;
        canvas.ok_or_else(||CANVAS.into())
    }
}

fn blend(id:u64,folder:bool,notes:&mut Vec<String>)->Blend{
    if matches!(id,10|12){note(notes,"发光混合按颜色减淡或添加还原，半透明边缘可能不同。");}
    let code=match id{
        0=>0,
        1..=4=>id+1,
        5=>21,
        6..=9|23..=26=>id,
        10=>9,
        11|12=>10,
        13..=22=>id-2,
        36=>22,
        30 if folder=>0,
        _=>{note(notes,"不能识别的混合模式已按正常显示。");0}
    };
    Blend::ALL[code as usize]
}
fn color(row:&Row<'_>,base:&str)->Option<[u8;3]>{
    let mut out=[0;3];
    for (channel,suffix) in out.iter_mut().zip(["Red","Green","Blue"]){
        let key=format!("{base}{suffix}");
        if !row.present(&key){return None;}
        *channel=((row.number(&key,0.) as i64 as u32)>>24) as u8;
    }
    Some(out)
}
fn palette(rgb:[u8;3])->u8{
    LAYER_TAGS.iter().enumerate().min_by_key(|(_,value)|{
        let n=u32::from_str_radix(&value[1..],16).unwrap_or(0);
        let [_,r,g,b]=n.to_be_bytes();
        rgb.into_iter().zip([r,g,b]).map(|(x,y)|i32::from(x.abs_diff(y)).pow(2)).sum::<i32>()
    }).map_or(0,|(i,_)|i as u8+1)
}
fn shift(n:f64)->i32{n.round().clamp(-1_000_000.,1_000_000.) as i32}
struct Entry{
    layer:Layer,
    next:u64,
    first:u64,
    image:u64,
    mask:u64,
    at:[i32;2],
    mask_at:[i32;2],
    fill:Option<Color>,
    special:bool,
}
impl Entry{
    fn read(row:&Row<'_>,notes:&mut Vec<String>)->Result<Self>{
        let id=row.index("MainId")?;
        if id==0{return Err(TREE.into());}
        let folder=row.index("LayerFolder")?;
        let typ=row.index("LayerType")?;
        let locks=row.index("LayerLock")?;
        let visibility=if row.present("LayerVisibility"){row.index("LayerVisibility")?}else{3};
        let output=row.index("OutputAttribute")?;
        let mode=row.index("LayerComposite")?;
        let name=row.text("LayerName",4096).map(|s|s.chars().filter(|v|!v.is_control()).take(180).collect::<String>())
            .filter(|s|!s.trim().is_empty()).unwrap_or_else(||format!("CLIP 图层 {id}"));
        let mut layer=Layer::empty(id,name);
        layer.group=folder&1!=0;
        layer.expanded=folder&16==0;
        layer.visible=visibility&1!=0&&!(typ==800&&output&2!=0);
        layer.locked=locks&1!=0||typ==1584;
        layer.alpha_lock=locks&16!=0;
        layer.clip=row.number("LayerClip",0.)!=0.;
        layer.blend=blend(mode,layer.group,notes);
        layer.passthrough=layer.group&&mode==30;
        layer.opacity=(row.number("LayerOpacity",256.).clamp(0.,256.)*65535./256.).round() as u16;
        let mask=row.index("LayerLayerMaskMipmap")?;
        layer.mask_enabled=mask==0||visibility&2!=0;
        layer.mask_linked=mask==0||!row.present("LayerSelect")||row.index("LayerSelect")?&256!=0;
        let badge=if row.index("LayerUsePaletteColor")?&1!=0{color(row,"LayerPalette")}else{None};
        if let Some(rgb)=badge{layer.tag=palette(rgb);}
        let paper=typ==1584;
        let mono=row.present("MonochromeFillInfo")&&row.number("DrawColorEnable",0.)!=0.;
        let fill=if paper||mono{
            let [r,g,b]=color(row,"DrawColorMain").unwrap_or([255;3]).map(|c|u16::from(c)*257);
            Some([r,g,b,65535])
        }else{None};
        let mut at=[0;2];
        let mut mask_at=[0;2];
        for (k,axis) in ["X","Y"].into_iter().enumerate(){
            let origin=row.number(&format!("LayerOffset{axis}"),0.);
            let render=if row.present("DrawToRenderOffscreenType"){0.}else{row.number(&format!("LayerRenderOffscrOffset{axis}"),0.)};
            at[k]=shift(origin+render);
            mask_at[k]=shift(origin+row.number(&format!("LayerMaskOffset{axis}"),0.)+row.number(&format!("LayerMaskOffscrOffset{axis}"),0.));
        }
        let image=if layer.group||fill.is_some(){0}else{row.index("LayerRenderMipmap")?};
        let special=!layer.group&&fill.is_none()&&(
            !matches!(typ,1|3)
            ||["TextLayerString","TextLayerAttributes","TextLayerStringArray","GradationFillInfo","ResizableImageInfo","FilterLayerInfo"]
                .iter().any(|s|row.present(s))
            ||["VectorNormalStrokeIndex","VectorNormalBalloonIndex","VectorNormalFillIndex","MaterialContentType"]
                .iter().any(|s|row.number(s,0.)!=0.)
            ||row.number("DrawToRenderOffscreenType",0.)==10.
        );
        let effects=row.number("LayerEffectAttached",0.)!=0.||row.number("ComicFrameLineMipmap",0.)!=0.;
        if effects{note(notes,EFFECTS);}
        let reference=row.number("ReferenceLayer",0.)!=0.||row.number("ReferLayer",0.)!=0.;
        let draft=output&1!=0||row.number("DraftLayer",0.)!=0.;
        layer.metadata.insert("interchange.clip.layer.v1".into(),serde_json::json!({
            "sourceId":id,"type":typ,"blend":mode,"draft":draft,"reference":reference,
            "tag":badge,"offset":at,"maskOffset":mask_at,"cached":special,"paper":paper,"effects":effects,
        }).to_string().into());
        Ok(Self{layer,next:row.index("LayerNextIndex")?,first:row.index("LayerFirstChildIndex")?,
            image,mask,at,mask_at,fill,special})
    }
}

fn ordered(db:&mut Database<'_>,canvas:&Canvas,work:&mut Budget<'_>,notes:&mut Vec<String>)->Result<Vec<Entry>>{
    let mut map=BTreeMap::new();
    db.each("Layer",4096,4*MIB,|r|{
        if !canvas.belongs(r)?{return Ok(());}
        if map.len()>MAX_LAYERS{return Err(LIMIT.into());}
        work.claim(4096)?;
        let entry=Entry::read(r,notes)?;
        if map.insert(entry.layer.id,entry).is_some(){return Err(TREE.into());}
        Ok(())
    })?;
    let root=map.remove(&canvas.root).ok_or(TREE)?;
    let mut todo=vec![(root.first,None,0)];
    let mut out=Vec::new();
    while let Some((id,parent,depth))=todo.pop(){
        if id==0{continue;}
        if depth>32{return Err(TREE.into());}
        let mut entry=map.remove(&id).ok_or(TREE)?;
        entry.layer.parent=parent;
        todo.push((entry.next,parent,depth));
        if entry.layer.group{
            todo.push((entry.first,Some(id),depth+1));
        }
        out.push(entry);
    }
    if !map.is_empty(){note(notes,"未挂接在当前画布上的图层记录已跳过。");}
    if out.iter().all(|item|item.layer.group){return Err(MISSING.into());}
    Ok(out)
}

fn links(db:&mut Database<'_>,table:&str,target:&str,wanted:&BTreeSet<u64>)->Result<BTreeMap<u64,u64>>{
    let mut map=BTreeMap::new();
    db.each(table,65536,2*MIB,|row|{
        let id=row.index("MainId")?;
        if wanted.contains(&id){
            let value=row.index(target)?;
            if value==0||map.insert(id,value).is_some(){return Err(MISSING.into());}
        }
        Ok(())
    })?;
    if map.len()!=wanted.len(){return Err(MISSING.into());}
    Ok(map)
}

pub(super) struct Plan{entries:Vec<Entry>,screens:BTreeMap<u64,Screen>}
impl Plan{
    pub fn read(db:&mut Database<'_>,canvas:&Canvas,work:&mut Budget<'_>,notes:&mut Vec<String>)->Result<Self>{
        if !canvas.supported{return Err(CANVAS.into());}
        let mut entries=ordered(db,canvas,work,notes)?;
        for table in ["TimeLine","Track","Ruler","RulerPerspective"]{
            if db.has(table){
                let mut present=false;
                db.each(table,65536,4*MIB,|_|{present=true;Ok(())})?;
                if present{
                    note(notes,if matches!(table,"Ruler"|"RulerPerspective"){EFFECTS}
                        else{"已读取当前画面。时间轴、相机及音频未导入。"});
                }
            }
        }
        let wanted=entries.iter().flat_map(|v|[v.image,v.mask]).filter(|&v|v!=0).collect::<BTreeSet<_>>();
        let mut screens=BTreeMap::new();
        if !wanted.is_empty(){
            work.claim(wanted.len()*768)?;
            let first=links(db,"Mipmap","BaseMipmapInfo",&wanted)?;
            let second=links(db,"MipmapInfo","Offscreen",&first.values().copied().collect())?;
            let needed=second.values().copied().collect::<BTreeSet<_>>();
            for entry in &mut entries{
                for id in [&mut entry.image,&mut entry.mask]{
                    if *id!=0{
                        *id=first.get(id).and_then(|key|second.get(key)).copied().ok_or(MISSING)?;
                    }
                }
            }
            db.each("Offscreen",65536,2*MIB,|row|{
                let id=row.index("MainId")?;
                if !needed.contains(&id){return Ok(());}
                let reference=if let Some(raw)=row.bytes("BlockData"){
                    std::borrow::Cow::Borrowed(raw)
                }else if let Some(raw)=row.text("BlockData",128){
                    std::borrow::Cow::Owned(raw.as_bytes().to_vec())
                }else if !row.present("BlockData"){std::borrow::Cow::Borrowed(&[] as &[u8])}
                else{return Err(MISSING.into());};
                let screen=Screen::parse(row.bytes("Attribute").ok_or(MISSING)?,&reference,work)?;
                if screens.insert(id,screen).is_some(){return Err(MISSING.into());}
                Ok(())
            })?;
            if screens.len()!=needed.len(){return Err(MISSING.into());}
        }
        Ok(Self{entries,screens})
    }

    pub fn render(
        self,src:&mut (impl Read+Seek),archive:&Archive,canvas:&Canvas,
        work:&mut Budget<'_>,notes:&mut Vec<String>,
    )->Result<(Document,usize)>{
        let [w,h]=canvas.size;
        let mut doc=Document::new(w,h,Depth::Eight)?;
        doc.dpi=canvas.dpi;
        doc.paper=None;
        doc.layers.clear();
        let mut missing=0;
        let mut complete=false;
        for item in self.entries{
            work.ctx.checkpoint()?;
            let mut layer=item.layer;
            if !layer.group{
                if let Some(color)=item.fill{
                    blocks::fill(&mut layer.pixels,canvas.size,color,work)?;
                }else if let Some(screen)=self.screens.get(&item.image){
                    let (pixels,border)=blocks::decode(src,archive,screen,false,canvas.size,item.at,work)?;
                    if border{note(notes,"画布外有像素。导入图层仅含画布内的区域，请保留原件。");}
                    if item.special&&!screen.occupied()&&pixels.is_empty(){
                        missing+=1;
                        continue;
                    }
                    complete|=!pixels.is_empty();
                    if item.special{note(notes,SPECIAL);}
                    layer.pixels=pixels;
                }else if item.special&&item.image==0{
                    missing+=1;
                    continue;
                }else{return Err(MISSING.into());}
            }
            if item.mask!=0{
                let screen=self.screens.get(&item.mask).ok_or(MISSING)?;
                let (coverage,_)=blocks::decode(src,archive,screen,true,canvas.size,item.mask_at,work)?;
                layer.mask=Some(coverage);
                layer.mask_default=if screen.opaque{65535}else{0};
            }
            doc.layers.push(layer);
        }
        if missing!=0&&!complete{return Err(MISSING.into());}
        doc.canonicalize()?;
        doc.active=doc.layers.iter().find(|l|!l.group&&l.id==canvas.current)
            .or_else(||doc.layers.iter().rev().find(|l|!l.group&&doc.editable(l.id)))
            .or_else(||doc.layers.iter().rev().find(|l|!l.group)).ok_or(MISSING)?.id;
        doc.validate()?;
        Ok((doc,missing))
    }
}
