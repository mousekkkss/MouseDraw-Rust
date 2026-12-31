use super::*;

#[derive(Clone)]
pub struct Clipboard{pub size:Coord,pub depth:Depth,pub pixels:Tiles}
#[derive(Debug,Clone,Copy,PartialEq,Eq)]
pub enum Paste{Place,Inside,Outside}
#[derive(Debug,Clone,Copy)]
pub enum Paint{Clear,Solid(Color)}
#[derive(Debug,Clone,Copy)]
pub struct Pass{
    pub paint:Paint,pub opacity:u16,pub blend:Blend,pub preserve_alpha:bool,pub outside:bool,
}
impl Pass{
    pub fn solid(color:Color)->Self{Self{paint:Paint::Solid(color),opacity:FULL,blend:Blend::Normal,preserve_alpha:false,outside:false}}
    pub fn clear(outside:bool)->Self{Self{paint:Paint::Clear,outside,..Self::solid(CLEAR)}}
}
fn luminance([r,g,b,_]:Color)->u16{
    ((u32::from(r)*299+u32::from(g)*587+u32::from(b)*114+500)/1000) as u16
}
pub(crate) fn over(original:Color,pass:Pass,strength:u16,mask:bool,x:u32,y:u32)->Color{
    if strength==0{return original;}
    match pass.paint{
        Paint::Clear=>{
            if mask{return alpha(mul(original[3],!strength));}
            let a=mul(original[3],!strength);
            if a==0{CLEAR}else{[original[0],original[1],original[2],a]}
        }
        Paint::Solid(value) if mask=>{
            let amount=mul(strength,value[3]);
            let gray=luminance(value);
            let d=[original[3],original[3],original[3],FULL];
            let s=[gray,gray,gray,FULL];
            alpha(blend_at(d,s,amount,pass.blend,x,y)[0])
        }
        Paint::Solid(value) if pass.preserve_alpha=>{
            if original[3]==0{return original;}
            let mut out=original;
            out[3]=FULL;
            out=blend_at(out,value,strength,pass.blend,x,y);
            out[3]=original[3];
            out
        }
        Paint::Solid(value)=>blend_at(original,value,strength,pass.blend,x,y),
    }
}
fn full_block(key:Coord,size:Coord)->bool{(key[0]+1)*EDGE<=size[0]&&(key[1]+1)*EDGE<=size[1]}
pub fn fill(doc:&mut Document,mut pass:Pass,work:&mut Work<'_>)->Result<()>{
    writeable(doc)?;
    let layer=doc.active_layer();
    let mask=doc.edit_mask;
    let source=if mask{layer.mask.as_ref().ok_or("图层没有蒙版")?}else{&layer.pixels};
    let base=if mask{alpha(layer.mask_default)}else{CLEAR};
    let clear=matches!(pass.paint,Paint::Clear);
    if !mask&&layer.alpha_lock{pass.preserve_alpha=true;}
    if clear&&pass.preserve_alpha{return Err("图层已锁定透明像素".into());}
    if pass.outside&&doc.selection.is_none(){return Err("请先建立选区".into());}
    if pass.opacity==0{return Err("不透明度为零".into());}
    if clear&&doc.selection.is_none(){
        doc.active_mut().forget_exterior(mask);
        if mask{
            let l=doc.active_mut();l.mask=Some(Tiles::default());l.mask_default=0;
        }else{doc.active_mut().pixels=Tiles::default();}
        return Ok(());
    }
    let selection=doc.selection.as_ref();
    let mut dest=source.clone();
    let only_existing=!mask&&(clear||pass.preserve_alpha);
    let iter:Box<dyn Iterator<Item=Coord>+'_>=if only_existing{
        Box::new(source.iter().map(|(key,_)|key))
    }else{pages(doc,selection,pass.outside)};
    let mut uniform=None;
    let mut any=false;
    for key in iter{
        work.checkpoint()?;
        let coverage=selection.and_then(|s|s.page(key));
        let default=selection.map_or(FULL,Selection::base);
        let unselected=if pass.outside{FULL}else{0};
        if coverage.map_or(default==unselected,|p|p.iter().all(|&v|v==unselected)){continue;}
        let default=if pass.outside{!default}else{default};
        let [w,h]=doc.tile_size(key);
        let old=source.tile(key);
        if let Paint::Solid(color)=pass.paint && !pass.preserve_alpha&&!mask&&pass.blend==Blend::Normal
            && pass.opacity==FULL&&color[3]==FULL&&coverage.is_none()&&default==FULL
            && full_block(key,doc.dimensions()){
            if uniform.is_none(){
                work.page()?;
                uniform=Tile::from_pixels(vec![quantize(color,doc.depth);PIXELS]).map(Arc::new);
            }
            work.reserve(96)?;
            dest.set(key,uniform.clone());any=true;
            continue;
        }
        work.page()?;
        let mut changed=false;
        let mut page=old.map_or_else(||vec![base;PIXELS],|tile|tile.read_pixels().into_owned());
        for dy in 0..h as usize{
            for dx in 0..w as usize{
                let i=dy*SIDE+dx;
                let a=coverage.map_or(default,|s|if pass.outside{!s[i]}else{s[i]});
                if a==0{continue;}
                let v=over(page[i],pass,mul(pass.opacity,a),mask,key[0]*EDGE+dx as u32,key[1]*EDGE+dy as u32);
                if page[i]!=v{page[i]=quantize(v,doc.depth);changed=true;}
            }
        }
        if changed{store(&mut dest,key,page,base);any=true;}
    }
    if !any{return Err("所选范围内没有可修改的像素".into());}
    if mask{doc.active_mut().mask=Some(dest);}else{doc.active_mut().pixels=dest;}
    Ok(())
}

pub fn copy(doc:&Document,merged:bool,work:&mut Work<'_>)->Result<Clipboard>{
    let layer=doc.active_layer();
    let mask=doc.edit_mask&&!merged;
    if layer.group&&!merged&&!mask{return Err("请先选择像素层，或使用合并复制".into());}
    let source=if mask{layer.mask.as_ref().ok_or("蒙版不存在")?}else{&layer.pixels};
    let selection=doc.selection.as_ref();
    let size=doc.dimensions();
    let depth=doc.depth;
    if !mask&&!merged&&selection.is_none(){
        if source.is_empty(){return Err("当前图层没有像素".into());}
        return Ok(Clipboard{size,depth,pixels:source.clone()});
    }
    let mut pixels=Tiles::default();
    let sparse=(!mask&&!merged)||(merged&&doc.paper.is_none());
    let iter:Box<dyn Iterator<Item=Coord>+'_>=if sparse{
        if merged{Box::new(doc.content_coords().into_iter())}else{Box::new(source.iter().map(|(k,_)|k))}
    }else{pages(doc,selection,false)};
    for key in iter{
        work.checkpoint()?;
        let sel=selection.and_then(|s|s.page(key));
        let default=selection.map_or(FULL,Selection::base);
        if sel.is_none()&&default==0{continue;}
        if sel.is_none()&&default==FULL&&!mask&&!merged{
            pixels.set(key,source.tile(key).cloned());continue;
        }
        work.page()?;
        let [w,h]=doc.tile_size(key);
        let mut page=if merged{
            flatten_tile(doc,key,true)
        }else{
            source.tile(key).map_or_else(||vec![alpha(layer.mask_default);PIXELS],|t|t.read_pixels().into_owned())
        };
        for (i,p) in page.iter_mut().enumerate(){
            if i%SIDE>=w as usize||i/SIDE>=h as usize{*p=CLEAR;continue;}
            if mask{*p=[p[3],p[3],p[3],FULL];}
            let amount=sel.map_or(default,|values|values[i]);
            if amount==0{*p=CLEAR;}
            else if amount!=FULL{p[3]=mul(p[3],amount);}
            *p=quantize(*p,depth);
        }
        store(&mut pixels,key,page,CLEAR);
    }
    if pixels.is_empty(){return Err("所选区域没有可复制的像素".into());}
    Ok(Clipboard{size,depth,pixels})
}
pub fn paste(doc:&mut Document,clip:&Clipboard,mode:Paste,work:&mut Work<'_>)->Result<LayerId>{
    let size=doc.dimensions();
    let mut layer=Layer::empty(0,"粘贴内容");
    if mode!=Paste::Place{
        let mut s=doc.selection.clone().ok_or("请先建立目标选区")?;
        work.reserve(s.bytes().saturating_mul(5))?;
        if mode==Paste::Outside{s.invert();}
        s.install_mask(&mut layer);
        layer.mask_linked=false;
    }
    if size==clip.size && (doc.depth==Depth::Sixteen||doc.depth==clip.depth){
        layer.pixels=clip.pixels.clone();
    }else{
        for (key,tile) in clip.pixels.iter(){
            work.checkpoint()?;
            let [w,h]=doc.tile_size(key);
            if w==0||h==0{continue;}
            if w==EDGE&&h==EDGE&&(doc.depth==Depth::Sixteen||doc.depth==clip.depth){
                layer.pixels.set(key,Some(tile.clone()));continue;
            }
            work.page()?;
            let mut page=vec![CLEAR;PIXELS];
            for y in 0..h as usize{
                for x in 0..w as usize{
                    let i=y*SIDE+x;
                    page[i]=quantize(tile.pixel(i),doc.depth);
                }
            }
            store(&mut layer.pixels,key,page,CLEAR);
        }
    }
    if layer.pixels.is_empty(){return Err("粘贴内容超出了目标画布".into());}
    let id=insert_layer(doc,layer)?;
    doc.selection=None;
    Ok(id)
}
pub fn extract(doc:&mut Document,cut:bool,work:&mut Work<'_>)->Result<LayerId>{
    if doc.edit_mask{return Err("请先回到图层内容".into());}
    if doc.selection.is_none()&&!cut{
        let mut editor=mousedraw_canvas::Editor::new(doc.clone());
        editor.duplicate_layer()?;
        *doc=editor.doc().clone();
        return Ok(doc.active);
    }
    if doc.selection.is_none(){return Err("请先建立选区".into());}
    if doc.layers.len()>=MAX_LAYERS{return Err("图层数量已达上限".into());}
    let clip=copy(doc,false,work)?;
    let name=format!("{} · {}",doc.active_layer().name,if cut{"剪切"}else{"拷贝"});
    if cut{fill(doc,Pass::clear(false),work)?;}
    let id=paste(doc,&clip,Paste::Place,work)?;
    doc.active_mut().name=name;
    Ok(id)
}
