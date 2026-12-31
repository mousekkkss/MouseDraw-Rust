use super::*;

pub(super) fn expand(mask:Selection,o:Options,w:&Work<'_>)->Result<Selection>{
    if o.scale==0{return Ok(mask);}
    let corner=if o.expand==Expand::Rect{sel::Corner::Sharp}else{sel::Corner::Round};
    let how=if o.scale<0{sel::Modify::Contract}else{sel::Modify::Expand};
    sel::modify(&mask,how,f32::from(o.scale.unsigned_abs()),false,corner,work(w).reserve(mask.bytes())?)
}

pub(super) fn include_edges(mask:&mut Selection,path:&Selection,aa:bool,w:&Work<'_>)->Result<()>{
    let original=mask.clone();
    let [width,height]=mask.size();
    let mut remaining=work(w).reserve(mask.bytes())?;
    for ([tx,ty],values) in path.iter(){
        w.checkpoint()?;
        let mut page=None;
        for y in ty*EDGE..((ty+1)*EDGE).min(height){
            for x in tx*EDGE..((tx+1)*EDGE).min(width){
                let k=tiles::offset(x,y);
                let value=values[k];
                if value==0||original.value(x,y)==FULL{continue;}
                if x>0&&original.value(x-1,y)==FULL||y>0&&original.value(x,y-1)==FULL||
                    x+1<width&&original.value(x+1,y)==FULL||y+1<height&&original.value(x,y+1)==FULL{
                    let dst=page.get_or_insert_with(||original.page([tx,ty]).map_or_else(||vec![0;PIXELS],|v|v.to_vec()));
                    dst[k]=if aa{value.max(dst[k])}else{FULL};
                }
            }
        }
        if let Some(page)=page{
            remaining=remaining.reserve(sel::PAGE_BYTES+96)?;
            mask.set_page([tx,ty],page)?;
        }
    }
    Ok(())
}

pub(super) fn paint(doc:&mut Document,mask:&Selection,req:&Request,w:&mut Work<'_>)->Result<()>{
    let o=&req.options;
    let locked=!doc.edit_mask&&doc.active_layer().alpha_lock;
    let erase=o.ink==Ink::Erase;
    if erase&&locked{return Err("锁定透明度的图层不能擦除".into());}
    let blend=if erase||locked||doc.edit_mask{Mix::Color(Blend::Normal)}else{o.blend};
    let pass=Pass{paint:if erase{Paint::Clear}else{Paint::Solid(req.color)},opacity:o.opacity,outside:false,
        blend:if let Mix::Color(mode)=blend{mode}else{Blend::Normal},preserve_alpha:locked||blend==Mix::Preserve};
    if mask.base()==FULL&&mask.bytes()==0&&doc.selection.is_none()&&blend!=Mix::Behind{
        return super::super::fill(doc,pass,w);
    }
    let current=doc.active_layer();
    let edit_mask=doc.edit_mask;
    let base=if edit_mask{alpha(current.mask_default)}else{CLEAR};
    let original=current.plane(edit_mask);
    let mut output=original.clone();
    let size=doc.dimensions();
    let mut any=false;
    let keys:Box<dyn Iterator<Item=Coord>+'_>=if !edit_mask&&(erase||pass.preserve_alpha){
        Box::new(original.iter().map(|(k,_)|k))
    }else if mask.base()==0{
        Box::new(mask.iter().map(|(k,_)|k))
    }else{Box::new(super::super::keys(size))};
    for key in keys{
        w.checkpoint()?;
        if mask.base()==0&&mask.page(key).is_none(){continue;}
        let [width,height]=doc.tile_size(key);
        let mut page:Option<Vec<Color>>=None;
        let old=original.tile(key);
        let strength=mask.page(key);
        let selection=doc.selection.as_ref().and_then(|s|s.page(key));
        let selection_base=doc.selection.as_ref().map_or(FULL,Selection::base);
        for yy in 0..height{
            let y=key[1]*EDGE+yy;
            for xx in 0..width{
                let x=key[0]*EDGE+xx;
                let k=yy as usize*SIDE+xx as usize;
                let area=strength.map_or(mask.base(),|a|a[k]);
                let weight=mul(pass.opacity,mul(area,selection.map_or(selection_base,|a|a[k])));
                if weight==0{continue;}
                let src=old.map_or(base,|t|t.pixel(k));
                let p=if blend==Mix::Behind{
                    if src[3]==FULL{continue;}
                    let mut under=req.color;
                    under[3]=mul(under[3],weight);
                    blend_at(under,src,FULL,Blend::Normal,x,y)
                }else{pixels::over(src,pass,weight,edit_mask,x,y)};
                let out=quantize(p,doc.depth);
                if out==src{continue;}
                if page.is_none(){w.page()?;}
                page.get_or_insert_with(||old.map_or_else(||vec![base;PIXELS],|t|t.read_pixels().into_owned()))[k]=out;
            }
        }
        if let Some(page)=page{store(&mut output,key,page,base);any=true;}
    }
    if !any{return Err("当前区域没有可修改的像素".into());}
    w.checkpoint()?;
    if edit_mask{doc.active_mut().mask=Some(output);}else{doc.active_mut().pixels=output;}
    Ok(())
}
