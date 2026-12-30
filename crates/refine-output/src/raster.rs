use super::*;

fn encoding(e:png::EncodingError)->String{format!("精修 PNG 写出失败，{e}")}

pub(super) fn png(
    sink:&mut impl Write,board:&Board,base:Option<Plane>,opt:Options<'_>,format:&Format,w:&mut Work<'_>,
)->Result<()>{
    let target=if let Format::Crop(id)=format{fit::crop_bounds(frame(board,id)?,board.size)?}else{full(board.size)};
    let [x0,y0,width,height]=target.map(|v|v as u32);
    w.take((2<<20)+width as usize*16)?;
    let mut scene=None;
    let source=if matches!(format,Format::Overlay){
        Plane{area:target,pixels:guides::draw(board,opt,w)?}
    }else{
        let p=background(board,base,w)?;
        if matches!(format,Format::Composite){
            let compositor=Scene::prepare(board,Some(p.clone()),opt.depth,w.left,w.ctx)?;
            w.take(compositor.bytes().saturating_sub(p.bytes()))?;
            scene=Some(compositor);
        }
        p
    };
    let mut info=png::Info::with_size(width,height);
    let ppm=(opt.dpi.clamp(1.,9600.)/0.0254).round()as u32;
    info.pixel_dims=Some(png::PixelDimensions{xppu:ppm,yppu:ppm,unit:png::Unit::Meter});
    let mut png=png::Encoder::with_info(sink,info).map_err(encoding)?;
    png.set_color(png::ColorType::Rgba);
    png.set_depth(if opt.depth==Depth::Sixteen{png::BitDepth::Sixteen}else{png::BitDepth::Eight});
    let mut writer=png.write_header().map_err(encoding)?;
    let mut stream=writer.stream_writer().map_err(encoding)?;
    let mut row=Vec::with_capacity(width as usize*8);
    for y in (0..height).step_by(EDGE as usize){
        let rows=(height-y).min(EDGE);
        let stripe=if let Some(scene)=&scene{
            let area=[0,y as i32,width as i32,rows as i32];
            Some(scene.render(View{area,size:[width,rows],compare:None},w.left,w.ctx)?)
        }else{None};
        let plane=stripe.as_ref().unwrap_or(&source);
        let x=x0-plane.area[0]as u32;
        let end=x+width;
        for j in 0..rows{
            w.ctx.checkpoint()?;
            let line=y+y0+j-plane.area[1]as u32;
            row.clear();
            let mut at=x;
            while at<end{
                let span=plane.pixels.row(at,line,end);
                if opt.depth==Depth::Sixteen{
                    for color in span{
                        for channel in color{row.extend_from_slice(&channel.to_be_bytes());}
                    }
                }else{
                    for &color in span{row.extend_from_slice(&canvas::rgba8(color));}
                }
                at+=span.len()as u32;
            }
            stream.write_all(&row).map_err(io)?;
        }
    }
    stream.finish().map_err(encoding)?;
    writer.finish().map_err(encoding)?;
    Ok(())
}

pub(super) fn editable(mut board:Board,base:Option<Plane>,opt:Options<'_>,w:&mut Work<'_>)->Result<Document>{
    let mut doc=new_doc(&board,opt)?;
    let base=background(&board,base,w)?;
    if board.source.is_none(){
        let data=base.png(opt.depth,w.left,w.ctx)?;
        w.take(data.len())?;
        board.source=Some(data);
        board.source_size=Some(board.size);
        board.scale=1.;
    }
    if board.follow_drawing{w.warn(OFFLINE);board.follow_drawing=false;}
    for (i,f) in board.boxes.iter_mut().enumerate(){
        if let Some(link)=&mut f.link{
            let next=format!("fit-offline-{}",i+1);
            if link.layer_id!=next{
                link.extra["sourceLayerId"]=std::mem::replace(&mut link.layer_id,next).into();
            }
            link.refresh_on_unlock=false;
            w.warn(OFFLINE);
        }
        if f.extra["generationLayers"].as_array().is_some_and(|ids|!ids.is_empty()){
            let previous=f.extra["generationLayers"].take();
            f.extra["sourceGenerationLayers"]=previous;
            if f.extra["generationSource"]=="picked"{f.extra["generationSource"]="scene".into();}
            w.warn(OFFLINE);
        }
    }
    let background_bytes=base.bytes();
    let image={
        let scene=Scene::prepare(&board,Some(base),opt.depth,w.left,w.ctx)?;
        let temp=scene.bytes().saturating_sub(background_bytes);
        scene.render(View::full(board.size),w.room(temp)?,w.ctx)?
    };
    w.take(image.bytes())?;
    doc.active_mut().pixels=image.pixels;
    doc.active_mut().name="精修合成".into();
    refine::note_fit(doc.active_mut(),"composite")?;
    let mut project=Project::default();
    project.board=Some(board);
    project.write_with_limit(&mut doc,w.left,w.ctx)?;
    drop(project);
    for s in doc.metadata.values(){w.take(s.len())?;}
    doc.validate()?;
    Ok(doc)
}
