use super::*;
mod cutout;

fn label(f:&Frame,index:usize)->String{
    let name=f.extra["label"].as_str().unwrap_or("").trim().chars().take(48).collect::<String>();
    if name.is_empty(){format!("区域 {} · {}",index+1,f.name)}else{format!("{name} · {}",f.name)}
}
fn group(doc:&mut Document,parent:Option<u64>,name:&str,visible:bool,expanded:bool,through:bool)->u64{
    let id=doc.layers.len()as u64+1;
    let mut l=Layer::empty(id,name);
    l.group=true;l.visible=visible;l.expanded=expanded;l.passthrough=through;l.parent=parent;
    doc.layers.push(l);
    id
}
fn child(doc:&mut Document,parent:u64,name:String)->Layer{
    let mut layer=Layer::empty(doc.layers.len()as u64+1,name);
    layer.parent=Some(parent);
    layer
}
fn capacity(board:&Board,all:bool,guides:bool)->Result<usize>{
    let mut count=1;
    if !board.boxes.is_empty(){count+=board.boxes.len()+1;if guides{count+=2;}}
    let mut any=false;
    for row in &board.boxes{
        if guides{count+=1+usize::from(fit::crop_bounds(row,board.size)?!=row.area);}
        if !row.candidates.is_empty(){
            any=true;
            count+=1+if all{row.candidates.len()}else{1};
        }
    }
    count+=usize::from(any);
    if count>canvas::MAX_LAYERS{return Err(LAYERS.into());}
    Ok(count)
}
fn translated(plane:Plane,canvas:[u32;2],extra:usize,w:&mut Work<'_>)->Result<Tiles>{
    let [x,y,width,height]=plane.area.map(|n|n as u32);
    if x>canvas[0]||y>canvas[1]||width>canvas[0]-x||height>canvas[1]-y{return Err(SIZE.into());}
    let mut pixels=Tiles::default();
    if x%EDGE==0&&y%EDGE==0{
        w.take(plane.bytes())?;
        if x==0&&y==0{return Ok(plane.pixels);}
        for ([i,j],src) in plane.pixels.iter(){
            pixels.set([x/EDGE+i,y/EDGE+j],Some(src.clone()));
        }
        return Ok(pixels);
    }
    let spare=plane.bytes().saturating_add(extra);
    for ([i,j],tile) in plane.pixels.iter(){
        w.ctx.checkpoint()?;
        let a=i*EDGE;let b=j*EDGE;
        let n=(width-a).min(EDGE);
        let rows=(height-b).min(EDGE);
        let before=pixels.len();
        w.room(spare.saturating_add(PAGE*4))?;
        for k in 0..rows{
            let start=(k*EDGE)as usize;
            pixels.blit([x+a,y+b+k],[n,1],&tile.pixels()[start..start+n as usize],canvas[0]);
        }
        w.take((pixels.len()-before)*PAGE)?;
    }
    Ok(pixels)
}

/// Original patches keep whole source pages by reference. Boundary pages
/// have to be clipped so hiding the base cannot reveal neighbouring paint.
fn original(base:&Plane,area:Area,w:&mut Work<'_>)->Result<Tiles>{
    let [x,y,width,height]=area.map(|n|n as u32);
    let end=x+width;let bottom=y+height;
    let mut crop=Tiles::default();
    for (key,tile) in base.pixels.window(tiles::coord(x,y),tiles::coord(end-1,bottom-1)){
        let [a,b]=key.map(|n|n*EDGE);
        if a>=x&&b>=y&&(a+EDGE).min(base.size()[0])<=end&&(b+EDGE).min(base.size()[1])<=bottom{
            w.take(112)?;
            crop.set(key,Some(tile.clone()));
            continue;
        }
        w.take(PAGE)?;
        let left=x.max(a);
        let count=end.min(a+EDGE)-left;
        for line in y.max(b)..bottom.min(b+EDGE){
            let i=tiles::offset(left,line);
            crop.blit([left,line],[count,1],&tile.pixels()[i..i+count as usize],base.size()[0]);
        }
    }
    Ok(crop)
}

fn markers(doc:&mut Document,board:&Board,opt:Options<'_>,w:&mut Work<'_>)->Result<()>{
    let guide_group=group(doc,None,"精修框与发送范围",false,false,false);
    for (i,row) in order(board){
        let crop=fit::crop_bounds(row,board.size)?;
        for (title,area,a) in [("发送范围",crop,60u16),("精修框",row.area,89u16)]{
            if a==60&&area==row.area{continue;}
            let mut item=child(doc,guide_group,format!("{title} {} {}",i+1,row.name));
            item.visible=false;
            item.opacity=a*257;
            item.pixels=guides::patch(row,area,w)?;
            doc.layers.push(item);
        }
    }
    let mut layer=child(doc,guide_group,"精修框标注".into());
    layer.pixels=guides::draw(board,opt,w)?;
    doc.layers.push(layer);
    Ok(())
}

pub(super) fn make(board:&Board,base:Option<Plane>,opt:Options<'_>,all:bool,guides:bool,w:&mut Work<'_>)->Result<Document>{
    let count=capacity(board,all,guides)?;
    w.take(count*2240)?;
    let base=background(board,base,w)?;
    let mut doc=new_doc(board,opt)?;
    doc.active_mut().name="精修底图".into();
    doc.active_mut().pixels=base.pixels.clone();
    if board.boxes.is_empty(){return Ok(doc);}
    let originals=group(&mut doc,None,"原始裁片",false,false,false);
    for (i,f) in order(board){
        let area=fit::crop_bounds(f,board.size)?;
        let mut layer=child(&mut doc,originals,format!("{} · {} × {}",label(f,i),area[2],area[3]));
        layer.pixels=original(&base,area,w)?;
        doc.layers.push(layer);
    }
    let mut results=None;
    let mut visible=vec![];
    for (i,f) in order(board){
        let Some(selected)=f.remembered()else{continue;};
        let parent=*results.get_or_insert_with(||group(&mut doc,None,"精修结果",true,true,true));
        let on=f.enabled&&f.result;
        let g=group(&mut doc,Some(parent),&label(f,i),on,all&&f.candidates.len()>1,true);
        let opacity=(fusion::Blend::read(board,f).opacity*255.).round()as u16*257;
        let replace=f.extra["removeBackground"].as_bool()
            .or_else(||board.settings["removeBackground"].as_bool()).unwrap_or(false);
        for (j,c) in f.candidates.iter().enumerate(){
            let chosen=c.id==selected.id;
            if !all&&!chosen{continue;}
            let tag=if chosen{" · 已选"}else{""};
            let mut layer=child(&mut doc,g,format!("精修 v{} · {}{tag}",j+1,f.name));
            let (paint,mask)=fusion::candidate_planes(board,&base,f,c,opt.depth,w.left,w.ctx)?;
            layer.pixels=translated(paint,board.size,mask.bytes(),w)?;
            layer.mask=Some(translated(mask,board.size,0,w)?);
            layer.mask_default=0;
            layer.opacity=opacity;
            layer.visible=chosen;
            refine::note_fit(&mut layer,&f.id)?;
            if chosen&&on{
                visible.push((doc.layers.len(),replace));
                doc.active=layer.id;
            }
            doc.layers.push(layer);
        }
    }
    cutout::correct(&mut doc,&visible,w)?;
    if guides{markers(&mut doc,board,opt,w)?;}
    doc.canonicalize()?;
    doc.validate()?;
    w.ctx.checkpoint()?;
    Ok(doc)
}
